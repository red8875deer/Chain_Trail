//! The measured error rates (ADR-0035 Part B): the corpus's file format, shared by the offline
//! test (`tests/error_rates.rs`), which recomputes every row from it, and the builder that
//! reads it from the chain (`examples/error_rates.rs`).
//!
//! `tests/error_rates/` holds one gzip-compressed JSON file per truth source:
//! `wasabi.json.gz` (CoinJoin detection), `court.json.gz` (service stops at court-documented
//! addresses) and `bitfinex.json.gz` (busy-wallet detection). Each holds the truth source's
//! whole population as the builder read it, every case with the chain data it was decided on,
//! and every population member left out with the reason. Where it came from is in
//! `SOURCES.md`; the error counts as of the last release in `baseline.json`.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;

use ct_core::{
    Address, AddressSummary, BlockRef, Chain, OutputSpend, ScriptType, TxInput, TxOutput, UtxoTx,
};
use ct_trace::testing::Recording;
use ct_trace::{LeadKind, Seed, TraceConfig, TraceReport};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The corpus may not grow past this (every file in `tests/error_rates/` together). Raised from
/// 8 MiB to 10 MiB for the Ethereum rows (ADR-0035 B.7): each court-account case keeps its whole
/// trace recording (about 1.2 MB for the 20 cases).
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;

pub const WASABI: &str = "wasabi.json.gz";
pub const COURT: &str = "court.json.gz";
pub const BITFINEX: &str = "bitfinex.json.gz";

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/error_rates")
}

/// The order cases are drawn in: SHA-256 of a fixed label and the key, as hex (ADR-0035 B.2:
/// hash-ordered, so nobody chooses which cases are measured).
pub fn draw_order(population: &str, key: &str) -> String {
    hex::encode(Sha256::digest(
        format!("chaintrail/error-rates/v1/{population}/{key}").as_bytes(),
    ))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn write_gz<T: Serialize>(name: &str, value: &T) -> String {
    let json = serde_json::to_vec(value).unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    gz.write_all(&json).unwrap();
    let bytes = gz.finish().unwrap();
    std::fs::create_dir_all(root()).unwrap();
    std::fs::write(root().join(name), &bytes).unwrap();
    sha256_hex(&bytes)
}

pub fn read_gz<T: DeserializeOwned>(name: &str) -> Result<T, String> {
    let path = root().join(name);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut json = Vec::new();
    flate2::read::GzDecoder::new(&bytes[..])
        .read_to_end(&mut json)
        .map_err(|e| format!("{name}: {e}"))?;
    serde_json::from_slice(&json).map_err(|e| format!("{name}: {e}"))
}

// ---- Transactions, stored without what the output script already says ----

/// A [`UtxoTx`] stored compactly and without loss: an output's address is left out when the
/// output script gives exactly that address (`ct_verify::btc::script::address`), and the
/// builder checks that [`expand`] gives back the very transaction it read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CTx {
    pub txid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<BlockRef>,
    pub version: u32,
    pub locktime: u32,
    pub fee: u64,
    pub vsize: u32,
    pub i: Vec<CIn>,
    pub o: Vec<COut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CIn {
    /// Previous transaction (`None` for a coinbase input).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<String>,
    pub n: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    pub v: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<ScriptType>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub c: bool,
    pub q: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct COut {
    /// The output's index when it is not its position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    /// The address when the script does not give it: `""` for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    pub v: u64,
    pub y: ScriptType,
    pub p: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn script_address(script_hex: &str) -> Option<String> {
    let bytes = hex::decode(script_hex).ok()?;
    ct_verify::btc::script::address(&bytes)
}

pub fn compact(tx: &UtxoTx) -> CTx {
    CTx {
        txid: tx.txid.clone(),
        block: tx.block.clone(),
        version: tx.version,
        locktime: tx.locktime,
        fee: tx.fee,
        vsize: tx.vsize,
        i: tx
            .inputs
            .iter()
            .map(|i| CIn {
                t: i.prev_txid.clone(),
                n: i.prev_vout,
                a: i.address.as_ref().map(|a| a.as_str().to_string()),
                v: i.value,
                y: i.script_type.clone(),
                c: i.is_coinbase,
                q: i.sequence,
                w: i.witness_script.clone(),
            })
            .collect(),
        o: tx
            .outputs
            .iter()
            .enumerate()
            .map(|(k, o)| {
                let own = o.address.as_ref().map(|a| a.as_str().to_string());
                COut {
                    n: (o.index as usize != k).then_some(o.index),
                    a: if script_address(&o.script_pubkey) == own {
                        None
                    } else {
                        Some(own.unwrap_or_default())
                    },
                    v: o.value,
                    y: o.script_type.clone(),
                    p: o.script_pubkey.clone(),
                }
            })
            .collect(),
    }
}

fn btc(a: &str) -> Address {
    Address::parse(Chain::Bitcoin, a).expect("a Bitcoin address in the corpus")
}

pub fn expand(c: &CTx) -> UtxoTx {
    UtxoTx {
        chain: Chain::Bitcoin,
        txid: c.txid.clone(),
        block: c.block.clone(),
        version: c.version,
        locktime: c.locktime,
        inputs: c
            .i
            .iter()
            .map(|i| TxInput {
                prev_txid: i.t.clone(),
                prev_vout: i.n,
                address: i.a.as_deref().map(btc),
                value: i.v,
                script_type: i.y.clone(),
                is_coinbase: i.c,
                sequence: i.q,
                witness_script: i.w.clone(),
            })
            .collect(),
        outputs: c
            .o
            .iter()
            .enumerate()
            .map(|(k, o)| TxOutput {
                index: o.n.unwrap_or(k as u32),
                address: match &o.a {
                    None => script_address(&o.p).map(|a| btc(&a)),
                    Some(a) if a.is_empty() => None,
                    Some(a) => Some(btc(a)),
                },
                value: o.v,
                script_type: o.y.clone(),
                script_pubkey: o.p.clone(),
            })
            .collect(),
        fee: c.fee,
        vsize: c.vsize,
    }
}

/// Chain data several cases share, stored once.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Pool {
    pub txs: BTreeMap<String, CTx>,
    pub outspends: BTreeMap<String, Vec<OutputSpend>>,
}

// ---- What a truth source says, and where it says it ----

/// A document or file a population was read from (details in `SOURCES.md`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceFile {
    pub id: String,
    pub url: String,
    pub sha256: String,
    /// The document's own date (filing date, commit date).
    pub dated: String,
}

/// A population member left out, and why.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Exclusion {
    pub key: String,
    pub reason: String,
}

// ---- CoinJoin detection: Wasabi 1.x coordinator rounds ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasabiCorpus {
    /// The date the chain was read (UTC).
    pub read: String,
    pub sources: Vec<SourceFile>,
    /// The coordinator's fee addresses, with the source file (by id) that names each.
    pub fee_addresses: Vec<FeeAddress>,
    /// Every transaction in the fee addresses' histories.
    pub population: Vec<HistoryTx>,
    /// Cases wanted (ADR-0035 B.2).
    pub sample_size: usize,
    /// The transactions that pay a fee address, in draw order, up to the last one needed:
    /// each admitted (its transaction is in `txs`) or left out with the reason.
    pub drawn: Vec<Drawn>,
    pub txs: BTreeMap<String, CTx>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeeAddress {
    pub address: String,
    pub source: String,
    /// Wasabi releases whose source names it.
    pub releases: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryTx {
    pub txid: String,
    pub height: u64,
    /// The fee address whose history lists it.
    pub address: String,
    /// It has an output paying that address.
    pub pays: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Drawn {
    pub txid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excluded: Option<String>,
}

// ---- Service stops at addresses court documents describe ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CourtCorpus {
    pub read: String,
    pub documents: Vec<SourceFile>,
    /// Every Defendant Property of every document, as Attachment A lists it.
    pub population: Vec<Property>,
    pub cases: Vec<CourtCase>,
    pub excluded: Vec<Exclusion>,
    /// The other transfers a complaint documents (time and amount) into a case's address,
    /// traced as a case is, from that transfer: reported beside the case, not counted (a case
    /// is an address, traced from the first documented transfer).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transfers: Vec<CourtCase>,
    pub pool: Pool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Property {
    /// The document's id (its case number).
    pub doc: String,
    /// Defendant Property number.
    pub dp: u32,
    /// The Attachment A entry, as printed.
    pub listed: String,
    /// The entry as a Bitcoin address, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// What the document says it is: `account` (an account or deposit address at an
    /// exchange: a trace should stop at a service there), `own` (an address the document
    /// describes in words of the defendants' ownership or control: it should not) or
    /// `connected` (an address the document only connects to the laundering, not as anyone's:
    /// no truth either way, so it is left out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// For `account`: the exchange, as the document names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// Where the document says so, and its words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}

impl Property {
    pub fn key(&self) -> String {
        format!("{} DP{}", self.doc, self.dp)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CourtCase {
    pub doc: String,
    pub dp: u32,
    pub address: String,
    /// The receipt R: the transaction that paid the address. The trace starts one coin
    /// before it ([`seed_of`]), so R is its first transaction and the coin R paid here is
    /// followed into the transaction that spent it.
    pub receipt: String,
    /// How R was chosen: the transfer the complaint documents, or the fixed rule.
    pub chosen_by: String,
    /// The complaint's words for a transfer into the address it documents (time and
    /// amount), when it documents one; R is that transfer unless `chosen_by` says why not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documented: Option<String>,
    pub seed: Seed,
    pub config: TraceConfig,
    /// What the trace read: transactions and spends by key (in the pool), address counts here.
    pub txs: Vec<String>,
    pub outspends: Vec<String>,
    pub summaries: BTreeMap<String, AddressSummary>,
    /// Transactions and spends this case read differently from the pool's copy (read at
    /// another time: a coin spent since, a transaction confirmed since). They take the
    /// pool's place for this case.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub own_txs: BTreeMap<String, CTx>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub own_outspends: BTreeMap<String, Vec<OutputSpend>>,
    /// What the engine decided when the case was recorded, for reading the file: the test
    /// recomputes every case with the engine being shipped and does not use this.
    pub recorded: String,
    /// For an exchange account: every receipt among the address's first receipts (the ones the
    /// fixed rule looks at) that pays it without spending from it, with the transactions that
    /// spent its coins there (in the pool), so the test can say how much the result depends on
    /// which receipt is traced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub survey: Vec<SurveyedReceipt>,
}

/// A receipt of a case's address and what spent its coins there.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SurveyedReceipt {
    pub receipt: String,
    /// The transactions that spent the coins it paid to the address (empty when left out).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spending: Vec<String>,
    /// Why it is not in the survey (a coin there unspent, the hosts disagreeing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<String>,
}

impl CourtCase {
    pub fn key(&self) -> String {
        format!("{} DP{}", self.doc, self.dp)
    }

    pub fn recording(&self, pool: &Pool) -> Recording {
        Recording {
            txs: self
                .txs
                .iter()
                .map(|t| {
                    (
                        t.clone(),
                        expand(self.own_txs.get(t).unwrap_or(&pool.txs[t])),
                    )
                })
                .collect(),
            outspends: self
                .outspends
                .iter()
                .map(|t| {
                    let s = self.own_outspends.get(t).unwrap_or(&pool.outspends[t]);
                    (t.clone(), s.clone())
                })
                .collect(),
            summaries: self.summaries.clone(),
            tip_height: None,
        }
    }
}

/// Hops a court case is traced: the seed coin into the receipt R (1), the coin R paid to the
/// address into the transaction S that spent it (2). Just enough to decide at S; S's outputs
/// are still checked for busy wallets before the hop limit stops them.
pub const COURT_MAX_HOPS: u32 = 2;

/// How every court case is traced: the app's defaults (`TraceConfig::default()`: budget,
/// minimum amount, stop level, address checks, peel-chain steps) except the hop limit.
/// Labels are off (`NoLabels`).
pub fn court_config() -> TraceConfig {
    TraceConfig {
        max_hops: COURT_MAX_HOPS,
        ..TraceConfig::default()
    }
}

/// Where a court case's trace starts: the coin R spends that is its largest input (the first
/// of equal ones), as `(txid, vout, address)`. `None` for a transaction without such an input.
pub fn seed_of(receipt: &UtxoTx) -> Option<(String, u32, Option<Address>)> {
    let mut best: Option<&ct_core::TxInput> = None;
    for i in receipt.inputs.iter().filter(|i| i.prev_txid.is_some()) {
        if best.is_none_or(|b| i.value > b.value) {
            best = Some(i);
        }
    }
    best.map(|i| {
        (
            i.prev_txid.clone().expect("filtered"),
            i.prev_vout,
            i.address.clone(),
        )
    })
}

/// The transactions that spent the coins `receipt` paid to `address`, as the recording has
/// them.
pub fn spending_of(r: &Recording, receipt: &str, address: &str) -> Vec<String> {
    let Some(tx) = r.txs.get(receipt) else {
        return Vec::new();
    };
    let spends = r.outspends.get(receipt);
    tx.outputs
        .iter()
        .filter(|o| o.address.as_ref().is_some_and(|a| a.as_str() == address))
        .filter_map(|o| {
            spends
                .and_then(|s| s.get(o.index as usize))
                .and_then(|s| s.spending_txid.clone())
        })
        .collect()
}

/// What a forward trace did with the coins at an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AtAddress {
    /// Stopped at a service there: by its activity (`busy`) or by the shape of the
    /// transaction that spent the coin (`shape`).
    Service {
        by: &'static str,
        confidence: ct_core::Confidence,
    },
    /// The coin went into a transaction taken for a CoinJoin.
    CoinJoin,
    /// Followed on through the transaction that spent it.
    Followed,
    /// Unspent.
    AtRest,
    /// The trace stopped there without deciding (budget, hop limit, data error).
    NotDecided(String),
}

impl AtAddress {
    pub fn describe(&self) -> String {
        match self {
            AtAddress::Service { by, confidence } => format!("service ({by}, {confidence})"),
            AtAddress::CoinJoin => "CoinJoin".into(),
            AtAddress::Followed => "followed".into(),
            AtAddress::AtRest => "at rest".into(),
            AtAddress::NotDecided(why) => format!("not decided: {why}"),
        }
    }
}

/// What the trace decided for the coins `receipt` paid to `address`, which `spending` spent
/// (forward), in the order the engine decides: a service at the address (by its activity, on
/// the coin, or by the shape of the spending transaction), a CoinJoin, followed on, unspent,
/// or stopped without a decision.
pub fn at_address(
    report: &TraceReport,
    address: &str,
    receipt: &str,
    spending: &[String],
) -> AtAddress {
    let here = |a: &Option<Address>| a.as_ref().is_some_and(|a| a.as_str() == address);
    let on_coin = |t: &Option<String>| t.as_deref() == Some(receipt);
    let spent_in = |t: &Option<String>| t.as_ref().is_some_and(|t| spending.contains(t));
    for l in &report.leads {
        if l.kind == LeadKind::Endpoint
            && here(&l.address)
            && (on_coin(&l.txid) || spent_in(&l.txid))
            && l.category == Some(ct_core::EntityCategory::UnknownService)
            && let ct_core::Claim::Inference {
                heuristic,
                confidence,
                ..
            } = &l.claim
        {
            let by = match heuristic.as_str() {
                "service.busy_address" => "busy",
                "service.tx_shape" => "shape",
                _ => "other",
            };
            return AtAddress::Service {
                by,
                confidence: *confidence,
            };
        }
    }
    if report.leads.iter().any(|l| {
        l.kind == LeadKind::Endpoint
            && l.category == Some(ct_core::EntityCategory::Mixer)
            && spent_in(&l.txid)
    }) {
        return AtAddress::CoinJoin;
    }
    if report
        .flows
        .iter()
        .any(|f| here(&f.from) && spending.contains(&f.txid))
    {
        return AtAddress::Followed;
    }
    for l in &report.leads {
        if !here(&l.address) || !on_coin(&l.txid) {
            continue;
        }
        match &l.kind {
            LeadKind::AtRest => return AtAddress::AtRest,
            LeadKind::Unexplored { stop } => {
                return AtAddress::NotDecided(format!("{stop:?}"));
            }
            _ => {}
        }
    }
    if report
        .small_branches
        .iter()
        .any(|b| here(&b.address) && b.txid == receipt)
    {
        return AtAddress::NotDecided("below the trace's minimum amount".into());
    }
    if report.leads.iter().any(|l| {
        l.kind == LeadKind::Endpoint
            && l.category == Some(ct_core::EntityCategory::Mixer)
            && l.txid.as_deref() == Some(receipt)
    }) {
        return AtAddress::NotDecided("the receipt itself was taken for a CoinJoin".into());
    }
    AtAddress::NotDecided("no lead at the address".into())
}

// ---- Busy-wallet detection: Bitfinex's own wallet list ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BitfinexCorpus {
    pub read: String,
    pub source: SourceFile,
    /// Every line of the list, as published.
    pub population: Vec<WalletLine>,
    pub cases: Vec<BusyCase>,
    pub excluded: Vec<Exclusion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalletLine {
    /// Line number in the file (from 1).
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BusyCase {
    pub line: usize,
    pub address: String,
    /// `hot` or `cold`, as the list says.
    pub role: String,
    /// What the list says the wallet holds.
    pub holds: String,
    /// The counts both hosts gave (they agreed on every confirmed count).
    pub summary: AddressSummary,
}

// ---- Busy-wallet detection on Ethereum and Tron: Bitfinex's own wallet list ----

/// The same list as [`BITFINEX`], its Ethereum and Tron lines (ADR-0035 B.7).
pub const BITFINEX_ACCOUNTS: &str = "bitfinex-accounts.json.gz";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountBusyCorpus {
    pub read: String,
    pub source: SourceFile,
    /// Every line of the list, as published.
    pub population: Vec<WalletLine>,
    pub cases: Vec<AccountBusyCase>,
    pub excluded: Vec<Exclusion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountBusyCase {
    pub line: usize,
    pub chain: Chain,
    pub address: String,
    /// `hot` or `cold`, as the list says.
    pub role: String,
    /// The list's label, as printed.
    pub label: String,
    /// The address's facts as the app's reader gave them (`AccountProvider::account`:
    /// Alchemy on Ethereum, Tronscan then TronGrid on Tron).
    pub summary: ct_core::AccountSummary,
    /// The reader's name and the chain tip read just before the summary.
    pub read_from: String,
    pub tip: u64,
    /// The sources "Verify facts" checked the summary against, each of another operator, and
    /// what it noted (the address was admitted only with no finding against it).
    pub checked_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

// ---- Deposit-address detection on Ethereum and Tron: court documents (ADR-0035 B.7) ----

/// Exchange accounts court documents name on Ethereum or Tron, each traced from the transfer
/// before the one that reached it.
pub const COURT_ACCOUNTS: &str = "court-accounts.json.gz";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CourtAccountCorpus {
    pub read: String,
    pub documents: Vec<SourceFile>,
    /// Every Ethereum or Tron address the documents print in full, with what they say of it.
    pub population: Vec<AccountProperty>,
    pub cases: Vec<AccountCourtCase>,
    pub excluded: Vec<Exclusion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountProperty {
    pub doc: String,
    /// How the document refers to it: `DP48` (a Defendant Property) or `¶178` (the paragraph
    /// that prints it).
    pub id: String,
    pub chain: Chain,
    /// As printed.
    pub listed: String,
    /// `account` (an account or deposit address at an exchange: a trace should stop there),
    /// `own` or `connected` (see [`Property::class`]).
    pub class: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// The asset the document says reached the account (`ETH`, a token symbol), when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    pub said: String,
    /// A transfer into it the document gives the amount and date of, as it words it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documented: Option<String>,
}

impl AccountProperty {
    pub fn key(&self) -> String {
        format!("{} {} {}", self.doc, self.id, self.listed.to_lowercase())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountCourtCase {
    pub key: String,
    pub chain: Chain,
    /// The account's address D.
    pub address: String,
    /// The transfer R that reached D, and how it was chosen.
    pub receipt: String,
    pub chosen_by: String,
    /// R's sender X: the trace starts at X, from the transfer [`Self::seed`] that paid X last
    /// before R, so R is its first hop and D is reached one transfer in.
    pub sender: String,
    pub seed: ct_trace::account::AccountSeed,
    pub config: ct_trace::account::AccountTraceConfig,
    pub recording: ct_trace::account::testing::AccountRecording,
    /// What the engine decided at D when the case was recorded, for reading the file: the test
    /// recomputes every case and does not use this.
    pub recorded: String,
    /// The sources "Verify facts" checked the recording against, and what it noted (a case is
    /// admitted only with no wrong fact).
    pub checked_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Hops a court account case is traced: the seed into X (none), R into D (1), D's own
/// payments (2): just enough to decide at D.
pub const COURT_ACCOUNT_MAX_HOPS: u32 = 2;

/// What a forward account trace did at an address D it reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AtAccount {
    /// Ended at D as a service: by the deposit-address rule (§4.1) or by D's own activity.
    Service {
        by: &'static str,
        confidence: ct_core::Confidence,
    },
    /// Ended at D as a contract (not a contract wallet).
    Contract,
    /// Followed on through D's payments.
    Followed,
    /// D still holds the funds.
    AtRest,
    /// The trace ended without deciding at D (start not followed, budget, hop limit, too small).
    NotDecided(String),
}

impl AtAccount {
    pub fn describe(&self) -> String {
        match self {
            AtAccount::Service { by, confidence } => format!("service ({by}, {confidence})"),
            AtAccount::Contract => "contract".into(),
            AtAccount::Followed => "followed".into(),
            AtAccount::AtRest => "at rest".into(),
            AtAccount::NotDecided(why) => format!("not decided: {why}"),
        }
    }
}

/// What the trace decided at `address`.
pub fn at_account(report: &ct_trace::account::AccountTraceReport, address: &str) -> AtAccount {
    let here = |a: &Address| a.as_str().eq_ignore_ascii_case(address);
    for l in &report.leads {
        if l.kind != LeadKind::Endpoint || !l.address.as_ref().is_some_and(here) {
            continue;
        }
        if let ct_core::Claim::Inference {
            heuristic,
            confidence,
            ..
        } = &l.claim
        {
            let by = match heuristic.as_str() {
                "account.deposit_address" => "deposit address",
                "service.busy_wallet" => "busy",
                "account.contract" => return AtAccount::Contract,
                _ => "other",
            };
            return AtAccount::Service {
                by,
                confidence: *confidence,
            };
        }
        return AtAccount::Contract;
    }
    if report.flows.iter().any(|f| here(&f.from)) {
        return AtAccount::Followed;
    }
    for l in &report.leads {
        if !l.address.as_ref().is_some_and(here) {
            continue;
        }
        match &l.kind {
            LeadKind::AtRest => return AtAccount::AtRest,
            LeadKind::Unexplored { stop } => return AtAccount::NotDecided(format!("{stop:?}")),
            _ => {}
        }
    }
    if !report.flows.iter().any(|f| here(&f.to)) {
        return AtAccount::NotDecided("the trace did not reach it".into());
    }
    AtAccount::NotDecided("no lead at the address".into())
}
