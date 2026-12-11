//! Make the short-trace set (ADR-0035): sample seeds from the chain, record each trace live,
//! and admit it only if it replays from its recording alone and the verifier finds nothing
//! wrong and nothing unverified within the check budget.
//!
//! ```sh
//! cargo run -p ct-verify --example short_traces -- bitcoin 150
//! CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo run -p ct-verify --example short_traces -- ethereum 40
//! CT_TRONGRID_KEY=… CT_TRONSCAN_KEY=… cargo run -p ct-verify --example short_traces -- tron 40
//! ```
//!
//! Every choice is fixed by hashes (which blocks, which transactions in them), and every
//! candidate considered is written to the manifest with its outcome, so the run can be
//! audited, resumed (it skips candidates already decided) and extended with a larger count.
//! A wrong fact found while admitting stops the run: it is a bug to look into, never a reason
//! to pick another seed. Keys are read from the environment only and removed from anything
//! written or printed.

#[path = "short_traces/scenarios.rs"]
mod scenarios;
#[path = "../tests/short/mod.rs"]
mod short;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ct_core::{Address, Chain};
use ct_providers::{AccountProvider, BitcoinProvider};
use ct_trace::account::testing::{AccountRecorder, UpTo};
use ct_trace::account::{AccountSeed, AccountTraceConfig, AllocationRule, trace_account};
use ct_trace::testing::Recorder;
use ct_trace::{Direction, NoLabels, Seed, TraceConfig, trace_bitcoin};
use ct_verify::account::FactSource;
use ct_verify::btc::{EsploraProofs, ProofSource};
use ct_verify::{Severity, Verification};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use short::{Candidate, Entry, Manifest, Trace};

/// What a seed's trace may use (ADR-0035 A.3).
const HOPS: u32 = 2;
const BTC_TXS: u32 = 12;
const BTC_CHAIN_STEPS: u32 = 12;
const ACCOUNT_ADDRESSES: u32 = 8;
const ACCOUNT_HISTORY: u32 = 20;
/// History rows a request: one more than the trace reads, so a busy address costs one page.
const PAGE_ROWS: usize = ACCOUNT_HISTORY as usize + 1;

/// Blocks from a seed to the block its trace runs as of: about 30 days (A.4).
const BTC_WINDOW: u64 = 4_320;
const ETH_WINDOW: u64 = 216_000;
const TRON_WINDOW: u64 = 864_000;

/// Sampled block ranges (A.2): the first block, and the margin kept below the tip besides
/// the window (Ethereum: below the finalized block; Tron: below the solidified block).
const BTC_FIRST: u64 = 300_000;
const BTC_MARGIN: u64 = 80;
const ETH_FIRST: u64 = 4_370_000;
const ETH_MARGIN: u64 = 64;
const TRON_FIRST: u64 = 7_000_000;
const TRON_MARGIN: u64 = 100;
/// Equal-output transactions are sampled from blocks of 2015 to 2024 only.
const BTC_EQUAL_FROM: u64 = 336_000;
const BTC_EQUAL_TO: u64 = 877_000;

/// Seconds the live check of one trace may take (A.5). A Bitcoin check reads every input's
/// previous transaction, about 4 a second: a transaction of 900 inputs takes 4 minutes.
const BTC_CHECK_SECS: u64 = 240;
const ACCOUNT_CHECK_SECS: u64 = 180;
/// Seconds the account checks take for each transaction a recording holds (three paced
/// node calls on Infura; two node calls and a Tronscan call on Tron, with keys): a candidate
/// estimated over the budget is not checked at all, so it spends no quota.
const ETH_SECS_PER_TX: f64 = 1.56;
/// Seconds a Bitcoin check takes per request (one host paced at 4 a second).
const BTC_SECS_PER_REQUEST: f64 = 0.26;
const TRON_SECS_PER_TX: f64 = 1.1;
/// Seconds the live checks of a chain's whole set may take, so its gate job (180 minutes)
/// keeps room for the golden cases and a second attempt (A.9).
const SET_CHECK_SECS: f64 = 9_000.0;

/// The smallest Bitcoin output followed forward from (sats).
const BTC_MIN_SEED: u64 = 10_000;

/// USDT on Tron, in hex.
const USDT_TRON_HEX: &str = "41a614f803b6fd780986a42c78ec9c7f77e6ded13c";
/// `transfer(address,uint256)`.
const TRANSFER: &str = "a9059cbb";

/// The scenario set (A.10): real transactions, chosen, each reaching an engine path the sampled
/// set rarely does; most are `ct-heuristics`' committed fixtures. (Name, the transaction the
/// scenario is about and its block, the seed: forward from an output, often one the scenario's
/// transaction spends, or backward from a transaction.) Each runs as the chain stood 4,320
/// blocks after the scenario's block, with the sampled set's settings and admission rules.
const SCENARIOS: [(&str, u64, &str, Direction, Option<u32>); 12] = [
    // A Lightning channel closed by both parties: from the funding output, and back.
    (
        "lightning-close",
        970_686,
        "a3d79b5f9d35ad4edc4db2d51077167fe8e616755344c90c1dfe8dad73069220",
        Direction::Forward,
        Some(0),
    ),
    (
        "lightning-close",
        970_686,
        "4f5e53ecd90bf9ee30a6b97f0b4a52ab6df71e1e28db348914c4bf26ec6e1a9d",
        Direction::Backward,
        None,
    ),
    // Forward, the close above leads into transactions too large to check within the budget;
    // this one (closed in aa67cb21…, both outputs still unspent 4,320 blocks later) is not.
    (
        "lightning-close",
        900_007,
        "aeb1b534c7744e02c08fa3bc050cda29b979502d45c916df7442bc3bd7aaaeee",
        Direction::Forward,
        Some(0),
    ),
    // Into a Whirlpool Tx0 (244 premix outputs).
    (
        "whirlpool-tx0",
        574_045,
        "d043acffbb029f5ea845288d9df58924d3caad40ef7efe87ceb86bc46c4ffd29",
        Direction::Forward,
        Some(12),
    ),
    // Into a JoinMarket round (with change).
    (
        "joinmarket",
        891_378,
        "8ee9afc2a1129242e0b01c75106bed28e3d6ed57d4019c29cf1922de8e7d59e2",
        Direction::Forward,
        Some(16),
    ),
    // Into a Wasabi 1.x round.
    (
        "wasabi1",
        593_826,
        "0967ef9be6b42c7efa28a2de26004a0765053958067d33a49910f2eca919284a",
        Direction::Forward,
        Some(83),
    ),
    // Into a chip split (42 inputs, 31 outputs).
    (
        "chip-split",
        641_401,
        "f0818884ce77bbce437ccfbe6083608e6f2fe8e3be9e71a9915bbf29905124a5",
        Direction::Forward,
        Some(1),
    ),
    // Into a post-mix merge (278 inputs).
    (
        "postmix-merge",
        597_336,
        "0103e3c83df45a56e60f0c66e6e5d406b922022bcc58f9c292964d30cdcfe18f",
        Direction::Forward,
        Some(0),
    ),
    // Into a regathering of 79 inputs with a round payment.
    (
        "regather",
        531_417,
        "bbceb9ae1b11e677f93e77166da3e3806d57d3d98fdf4bddc72733f0796ec703",
        Direction::Forward,
        Some(0),
    ),
    // Into a service's spend of 240 inputs.
    (
        "service-spend",
        534_241,
        "10228d2d4b4ad7b0da550e24305a7e2f6727ca881db600a3a08b9c47253b216e",
        Direction::Forward,
        Some(0),
    ),
    // Into a consolidation of 727 inputs to equal outputs.
    (
        "consolidation-equal",
        500_392,
        "f00b0f9bfa5a29033658d0a0a06feb4dc521371b52ee2ca6c1bed847c2577a44",
        Direction::Forward,
        Some(1),
    ),
    // Back to a block reward: a transaction spending block 600,000's coinbase.
    (
        "coinbase",
        600_662,
        "9807ac863d386928d705a21423e0d4801c7eaae5f6284977ca187957fe9b305c",
        Direction::Backward,
        None,
    ),
];

const RULES: [AllocationRule; 5] = [
    AllocationRule::ProRata,
    AllocationRule::Fifo,
    AllocationRule::Lifo,
    AllocationRule::Libr,
    AllocationRule::Poison,
];

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("refresh") {
        let (Some(set), Some(why)) = (args.get(1), args.get(2)) else {
            eprintln!("usage: short_traces refresh <set> <the engine change that explains it>");
            std::process::exit(2);
        };
        if let Err(e) = refresh(set, why).await {
            eprintln!("stopped: {e}");
            std::process::exit(1);
        }
        return;
    }
    let (Some(chain), Some(count)) = (args.first(), args.get(1).and_then(|c| c.parse().ok()))
    else {
        eprintln!(
            "usage: short_traces <bitcoin|ethereum|tron> <count> [max candidates] | short_traces <bitcoin|ethereum|arbitrum|optimism|base|tron>-scenarios 0 | short_traces refresh <set> <why>"
        );
        std::process::exit(2);
    };
    let max_candidates: usize = args
        .get(2)
        .and_then(|c| c.parse().ok())
        .unwrap_or(count * 6);
    let result = match chain.as_str() {
        "bitcoin" => {
            Sampler::new("bitcoin", count, max_candidates)
                .bitcoin()
                .await
        }
        "ethereum" => {
            Sampler::new("ethereum", count, max_candidates)
                .ethereum()
                .await
        }
        "tron" => Sampler::new("tron", count, max_candidates).tron().await,
        "bitcoin-scenarios" => {
            Sampler::new("bitcoin-scenarios", SCENARIOS.len(), SCENARIOS.len())
                .scenarios()
                .await
        }
        set => match scenarios::Net::from_set(set) {
            Some(net) => Sampler::new(set, 0, 0).account_scenarios(net).await,
            None => Err("the set is bitcoin, ethereum, tron or <chain>-scenarios".into()),
        },
    };
    if let Err(e) = result {
        eprintln!("stopped: {}", redact(&e));
        std::process::exit(1);
    }
}

/// Replace the stored report of every trace in `set` that no longer replays to it, after an
/// engine fix (A.7): the recording is kept as it is, so every fact the gate checks stays the
/// one checked when it was admitted. The new report must be served from the recording alone,
/// balance and hold no data error, as at admission; each replacement is listed in the
/// manifest with the commit and `why`. Never run it while the set's sampler runs (it rewrites
/// the manifest).
async fn refresh(set: &str, why: &str) -> Result<(), String> {
    let Some(mut m) = short::load_manifest(set) else {
        return Err(format!("{set}: no manifest"));
    };
    let commit = std::process::Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|c| !c.is_empty())
        .ok_or("no commit to name")?;
    let mut changed = Vec::new();
    for i in 0..m.traces.len() {
        let e = m.traces[i].clone();
        let t = short::read_trace(set, &e)?;
        if short::replay(&t).await.is_ok() {
            continue;
        }
        let fresh = short::replayed(&t)
            .await
            .map_err(|err| format!("{}: {err}", e.id))?;
        if !short::balances(&fresh) {
            return Err(format!("{}: the new report does not balance", e.id));
        }
        if let Some(err) = short::data_errors(&fresh).first() {
            return Err(format!(
                "{}: the new report stops on a data error: {err}",
                e.id
            ));
        }
        m.traces[i].sha256 = short::write_trace(&short::trace_path(set, &e.id), &fresh);
        m.refreshed.push(short::Refreshed {
            id: e.id.clone(),
            commit: commit.clone(),
            date: today(),
            why: why.to_string(),
        });
        println!("{}: report replaced", e.id);
        changed.push(e.id);
    }
    short::save_manifest(&m);
    println!("{set}: {} reports replaced", changed.len());
    Ok(())
}

/// Today's date (UTC), as YYYY-MM-DD.
fn today() -> String {
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = (now_secs() / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02}")
}

/// Keys never reach the manifest, the files or the terminal.
fn redact(s: &str) -> String {
    let mut out = s.to_string();
    for var in [
        "CT_ALCHEMY_KEY",
        "CT_INFURA_KEY",
        "CT_TRONGRID_KEY",
        "CT_TRONSCAN_KEY",
    ] {
        if let Some(k) = env_key(var) {
            out = out.replace(&k, "[key]");
        }
    }
    out
}

fn env_key(var: &str) -> Option<String> {
    std::env::var(var)
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| k.len() >= 8)
}

/// A number fixed by `label`: the sampler's order of blocks and transactions.
fn order(label: &str) -> u64 {
    let h = Sha256::digest(format!("chaintrail/short-traces/v1/{label}").as_bytes());
    u64::from_be_bytes(h[..8].try_into().unwrap())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A candidate seed found in a block.
struct Pick {
    stratum: &'static str,
    direction: Direction,
    tx: String,
    /// Bitcoin: the output followed forward.
    vout: Option<u32>,
    /// Account chains: the recipient and token.
    to: Option<Address>,
    token: Option<Address>,
}

fn dir_name(d: Direction) -> &'static str {
    match d {
        Direction::Forward => "forward",
        Direction::Backward => "backward",
    }
}

struct Sampler {
    manifest: Manifest,
    count: usize,
    max_candidates: usize,
    web: reqwest::Client,
}

enum Outcome {
    Admitted(Box<Trace>, f64),
    Excluded(String),
}

impl Sampler {
    fn new(chain: &str, count: usize, max_candidates: usize) -> Self {
        let mut manifest = short::load_manifest(chain).unwrap_or_else(|| Manifest {
            chain: chain.to_string(),
            ..Default::default()
        });
        let commit = std::process::Command::new("git")
            .args(["rev-parse", "--short=12", "HEAD"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if !commit.is_empty() && manifest.made_with.last() != Some(&commit) {
            manifest.made_with.push(commit);
        }
        Sampler {
            manifest,
            count,
            max_candidates,
            web: reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .user_agent("chaintrail-short-traces")
                .build()
                .unwrap(),
        }
    }

    /// Traces wanted in each stratum.
    fn quota(&self, strata: usize) -> usize {
        self.count.div_ceil(strata)
    }

    fn admitted_in(&self, stratum: &str, direction: &str) -> usize {
        self.manifest
            .traces
            .iter()
            .filter(|t| t.stratum == stratum && t.direction == direction)
            .count()
    }

    fn decided(&self, tx: &str, stratum: &str, direction: &str) -> bool {
        self.manifest
            .candidates
            .iter()
            .any(|c| c.tx == tx && c.stratum == stratum && c.direction == direction)
    }

    fn full(&self, strata: &[&str]) -> bool {
        let q = self.quota(strata.len() * 2);
        strata
            .iter()
            .all(|s| self.admitted_in(s, "forward") >= q && self.admitted_in(s, "backward") >= q)
    }

    /// Record the outcome of a candidate; a wrong fact or a replay that differs stops the run.
    fn decide(&mut self, block: u64, pick: &Pick, outcome: Result<Outcome, String>) -> bool {
        let direction = dir_name(pick.direction).to_string();
        let mut c = Candidate {
            block,
            tx: pick.tx.clone(),
            stratum: pick.stratum.to_string(),
            direction: direction.clone(),
            admitted: None,
            reason: None,
        };
        let stop = match outcome {
            Ok(Outcome::Admitted(trace, secs)) => {
                let trace = *trace;
                let id = format!(
                    "{:03}-{}-{}",
                    self.manifest.traces.len() + 1,
                    pick.stratum,
                    direction
                );
                let as_of = match &trace {
                    Trace::Bitcoin { config, .. } => config.as_of_height,
                    Trace::Account { config, .. } => config.as_of_height,
                }
                .unwrap();
                let sha256 =
                    short::write_trace(&short::trace_path(&self.manifest.chain, &id), &trace);
                eprintln!("  admitted as {id} (checked in {secs:.0} s)");
                self.manifest.traces.push(Entry {
                    id: id.clone(),
                    stratum: pick.stratum.to_string(),
                    direction,
                    block,
                    as_of,
                    sha256,
                    check_secs: (secs * 10.0).round() / 10.0,
                });
                c.admitted = Some(id);
                false
            }
            Ok(Outcome::Excluded(reason)) => {
                let reason = redact(&reason);
                eprintln!("  not admitted: {reason}");
                c.reason = Some(reason);
                false
            }
            Err(e) => {
                let e = redact(&e);
                eprintln!("  STOP: {e}");
                c.reason = Some(format!("stopped the sampler: {e}"));
                true
            }
        };
        self.manifest.candidates.push(c);
        short::save_manifest(&self.manifest);
        stop
    }

    fn candidates_left(&self) -> bool {
        let secs: f64 = self.manifest.traces.iter().map(|t| t.check_secs).sum();
        if secs >= SET_CHECK_SECS {
            eprintln!("the set's checks take {secs:.0} s: the time budget is used up");
            return false;
        }
        self.manifest.candidates.len() < self.max_candidates
    }

    // ---- Bitcoin ----

    async fn bitcoin(mut self) -> Result<(), String> {
        const STRATA: [&str; 5] = ["plain", "peel", "consolidation", "batch", "equal"];
        let esplora = "https://mempool.space/api";
        if self.manifest.heights == [0, 0] {
            let tip: u64 = self
                .text(&format!("{esplora}/blocks/tip/height"))
                .await?
                .trim()
                .parse()
                .map_err(|e| format!("tip: {e}"))?;
            self.manifest.heights = [BTC_FIRST, tip - BTC_WINDOW - BTC_MARGIN];
            self.manifest.window = BTC_WINDOW;
        }
        let [lo, hi] = self.manifest.heights;
        let live = ct_providers::default_bitcoin_provider().map_err(|e| e.to_string())?;
        let http = ct_providers::default_http_client().map_err(|e| e.to_string())?;
        let a = EsploraProofs::mempool_space(http.clone());
        let b = EsploraProofs::blockstream(http);
        let mut seen_blocks = std::collections::HashSet::new();
        for k in 0u64.. {
            if self.full(&STRATA) || !self.candidates_left() {
                break;
            }
            let height = lo + order(&format!("bitcoin/block/{k}")) % (hi - lo + 1);
            if !seen_blocks.insert(height) {
                continue;
            }
            let hash = self
                .text(&format!("{esplora}/block-height/{height}"))
                .await?;
            let raw = self
                .bytes(&format!("{esplora}/block/{}/raw", hash.trim()))
                .await?;
            let txs = block_txs(&raw).map_err(|e| format!("block {height}: {e}"))?;
            eprintln!("block {height}: {} transactions", txs.len());
            for pick in btc_picks(height, &txs) {
                let dir = dir_name(pick.direction);
                if self.admitted_in(pick.stratum, dir) >= self.quota(STRATA.len() * 2)
                    || self.decided(&pick.tx, pick.stratum, dir)
                {
                    continue;
                }
                eprintln!("{} {dir} {}", pick.stratum, pick.tx);
                let outcome = btc_candidate(&live, &a, &b, height, &pick).await;
                if self.decide(height, &pick, outcome) {
                    return Err("a wrong fact or a replay difference: see the manifest".into());
                }
                if !self.candidates_left() {
                    break;
                }
            }
        }
        self.summary();
        Ok(())
    }

    /// The scenario set: each scenario decided once, in the list's order, by the same rules.
    async fn scenarios(mut self) -> Result<(), String> {
        let blocks = SCENARIOS.iter().map(|s| s.1);
        self.manifest.heights = [blocks.clone().min().unwrap(), blocks.max().unwrap()];
        self.manifest.window = BTC_WINDOW;
        let live = ct_providers::default_bitcoin_provider().map_err(|e| e.to_string())?;
        let http = ct_providers::default_http_client().map_err(|e| e.to_string())?;
        let a = EsploraProofs::mempool_space(http.clone());
        let b = EsploraProofs::blockstream(http);
        for (name, block, tx, direction, vout) in SCENARIOS {
            let pick = Pick {
                stratum: name,
                direction,
                tx: tx.to_string(),
                vout,
                to: None,
                token: None,
            };
            let dir = dir_name(direction);
            if self.decided(tx, name, dir) {
                continue;
            }
            eprintln!("{name} {dir} {tx}");
            let outcome = btc_candidate(&live, &a, &b, block, &pick).await;
            if self.decide(block, &pick, outcome) {
                return Err("a wrong fact or a replay difference: see the manifest".into());
            }
        }
        self.summary();
        Ok(())
    }

    // ---- Ethereum ----

    async fn ethereum(mut self) -> Result<(), String> {
        const STRATA: [&str; 2] = ["ether", "token"];
        let key = env_key("CT_ALCHEMY_KEY").ok_or("set CT_ALCHEMY_KEY")?;
        let infura = env_key("CT_INFURA_KEY").ok_or("set CT_INFURA_KEY")?;
        let rpc = format!("{}/{key}", ct_providers::ALCHEMY_URL);
        if self.manifest.heights == [0, 0] {
            let fin = self
                .rpc(&rpc, "eth_getBlockByNumber", json!(["finalized", false]))
                .await?;
            let fin = hex_u64(&fin["number"]).ok_or("no finalized block")?;
            self.manifest.heights = [ETH_FIRST, fin - ETH_WINDOW - ETH_MARGIN];
            self.manifest.window = ETH_WINDOW;
        }
        let [lo, hi] = self.manifest.heights;
        let http = ct_providers::default_http_client().map_err(|e| e.to_string())?;
        let k = key.clone();
        let alchemy = ct_providers::evm_provider(
            Chain::Ethereum,
            http.clone(),
            Arc::new(move || Some(k.clone())),
        )
        .expect("Ethereum")
        .with_page_rows(PAGE_ROWS);
        let sources_owned: Vec<Box<dyn FactSource>> = vec![
            Box::new(
                ct_verify::account::eth::EthRpc::infura(infura, http.clone())
                    .with_names(Arc::new(http.clone())),
            ),
            Box::new(ct_verify::account::eth::EthRpc::alchemy(key, http.clone())),
            Box::new(ct_verify::account::eth::EthRpc::publicnode(http)),
        ];
        let sources: Vec<&dyn FactSource> = sources_owned.iter().map(|s| s.as_ref()).collect();
        self.accounts(
            &STRATA,
            lo,
            hi,
            "ethereum",
            &alchemy,
            &sources,
            |s, height| {
                let rpc = rpc.clone();
                Box::pin(async move { s.eth_picks(&rpc, height).await })
            },
        )
        .await
    }

    async fn eth_picks(&self, rpc: &str, height: u64) -> Result<Vec<Pick>, String> {
        let block = self
            .rpc(
                rpc,
                "eth_getBlockByNumber",
                json!([format!("0x{height:x}"), true]),
            )
            .await?;
        let mut ether = Vec::new();
        let mut token = Vec::new();
        for t in block["transactions"].as_array().into_iter().flatten() {
            let hash = t["hash"].as_str().unwrap_or_default().to_string();
            let (Some(to), Some(input)) = (t["to"].as_str(), t["input"].as_str()) else {
                continue;
            };
            let value = t["value"].as_str().unwrap_or("0x0");
            if input == "0x" && value != "0x0" {
                if let Ok(to) = Address::parse(Chain::Ethereum, to) {
                    ether.push((hash, to, None));
                }
            } else if input.len() == 138 && input[2..10] == *TRANSFER {
                let recipient = format!("0x{}", &input[34..74]);
                let amount = u128::from_str_radix(&input[74..138], 16).unwrap_or(0);
                if amount > 0
                    && let (Ok(r), Ok(tok)) = (
                        Address::parse(Chain::Ethereum, &recipient),
                        Address::parse(Chain::Ethereum, to),
                    )
                {
                    token.push((hash, r, Some(tok)));
                }
            }
        }
        Ok(account_picks(height, [("ether", ether), ("token", token)]))
    }

    // ---- Tron ----

    async fn tron(mut self) -> Result<(), String> {
        const STRATA: [&str; 2] = ["trx", "usdt"];
        let grid = "https://api.trongrid.io";
        if self.manifest.heights == [0, 0] {
            let now = self
                .tron_post(&format!("{grid}/walletsolidity/getnowblock"), json!({}))
                .await?;
            let solid = now["block_header"]["raw_data"]["number"]
                .as_u64()
                .ok_or("no solidified block")?;
            self.manifest.heights = [TRON_FIRST, solid - TRON_WINDOW - TRON_MARGIN];
            self.manifest.window = TRON_WINDOW;
        }
        let [lo, hi] = self.manifest.heights;
        let keys = ct_providers::HostKeys::default();
        ct_providers::set_tron_keys(
            &keys,
            env_key("CT_TRONGRID_KEY"),
            env_key("CT_TRONSCAN_KEY"),
        );
        let http = ct_providers::http_client_with_keys(keys).map_err(|e| e.to_string())?;
        let live = ct_providers::FallbackAccount::new(vec![
            Box::new(
                ct_providers::TronGrid::mainnet(http.clone())
                    .with_tronscan_heights(
                        "apilist.tronscanapi.com",
                        "https://apilist.tronscanapi.com",
                    )
                    .with_page_rows(PAGE_ROWS),
            ),
            Box::new(ct_providers::Tronscan::mainnet(http.clone())),
        ])
        .with_account_order(&[1, 0]);
        let sources_owned: Vec<Box<dyn FactSource>> = vec![
            Box::new(ct_verify::account::tron::TronNode::trongrid(http.clone())),
            Box::new(ct_verify::account::tron::Tronscan::mainnet(http)),
        ];
        let sources: Vec<&dyn FactSource> = sources_owned.iter().map(|s| s.as_ref()).collect();
        self.accounts(&STRATA, lo, hi, "tron", &live, &sources, |s, height| {
            Box::pin(async move { s.tron_picks(height).await })
        })
        .await
    }

    async fn tron_picks(&self, height: u64) -> Result<Vec<Pick>, String> {
        let block = self
            .tron_post(
                "https://api.trongrid.io/wallet/getblockbynum",
                json!({ "num": height }),
            )
            .await?;
        let mut trx = Vec::new();
        let mut usdt = Vec::new();
        for t in block["transactions"].as_array().into_iter().flatten() {
            if t["ret"][0]["contractRet"].as_str() != Some("SUCCESS") {
                continue;
            }
            let hash = t["txID"].as_str().unwrap_or_default().to_string();
            let c = &t["raw_data"]["contract"][0];
            let v = &c["parameter"]["value"];
            match c["type"].as_str() {
                Some("TransferContract") if v["amount"].as_u64().unwrap_or(0) > 0 => {
                    if let Some(Ok(to)) = v["to_address"].as_str().map(Address::tron_from_hex) {
                        trx.push((hash, to, None));
                    }
                }
                Some("TriggerSmartContract")
                    if v["contract_address"].as_str() == Some(USDT_TRON_HEX) =>
                {
                    let data = v["data"].as_str().unwrap_or_default();
                    if data.len() == 136 && data.starts_with(TRANSFER) {
                        let amount = u128::from_str_radix(&data[72..136], 16).unwrap_or(0);
                        let to = Address::tron_from_hex(&format!("41{}", &data[32..72]));
                        let token = Address::tron_from_hex(USDT_TRON_HEX);
                        if amount > 0
                            && let (Ok(to), Ok(token)) = (to, token)
                        {
                            usdt.push((hash, to, Some(token)));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(account_picks(height, [("trx", trx), ("usdt", usdt)]))
    }

    // ---- account chains ----

    #[allow(clippy::too_many_arguments)]
    async fn accounts<F>(
        &mut self,
        strata: &[&str],
        lo: u64,
        hi: u64,
        chain: &str,
        live: &dyn AccountProvider,
        sources: &[&dyn FactSource],
        picks: F,
    ) -> Result<(), String>
    where
        F: for<'s> Fn(
            &'s Sampler,
            u64,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Vec<Pick>, String>> + 's>,
        >,
    {
        let mut seen_blocks = std::collections::HashSet::new();
        for k in 0u64.. {
            if self.full(strata) || !self.candidates_left() {
                break;
            }
            let height = lo + order(&format!("{chain}/block/{k}")) % (hi - lo + 1);
            if !seen_blocks.insert(height) {
                continue;
            }
            let found = picks(self, height).await?;
            eprintln!("block {height}: {} candidates", found.len());
            for pick in found {
                let dir = dir_name(pick.direction);
                if self.admitted_in(pick.stratum, dir) >= self.quota(strata.len() * 2)
                    || self.decided(&pick.tx, pick.stratum, dir)
                {
                    continue;
                }
                let rule = RULES[self.manifest.candidates.len() % RULES.len()];
                eprintln!("{} {dir} {} ({rule:?})", pick.stratum, pick.tx);
                let outcome =
                    account_candidate(live, sources, height, &pick, rule, self.manifest.window)
                        .await;
                if self.decide(height, &pick, outcome) {
                    return Err("a wrong fact or a replay difference: see the manifest".into());
                }
                if !self.candidates_left() {
                    break;
                }
            }
        }
        self.summary();
        Ok(())
    }

    fn summary(&self) {
        eprintln!(
            "{}: {} traces admitted of {} candidates",
            self.manifest.chain,
            self.manifest.traces.len(),
            self.manifest.candidates.len()
        );
    }

    // ---- requests (errors never carry the URL, which may hold a key) ----

    async fn text(&self, url: &str) -> Result<String, String> {
        let r = self
            .web
            .get(url)
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        if !r.status().is_success() {
            return Err(format!("HTTP {}", r.status()));
        }
        r.text().await.map_err(|e| e.without_url().to_string())
    }

    async fn bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        let r = self
            .web
            .get(url)
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        if !r.status().is_success() {
            return Err(format!("HTTP {}", r.status()));
        }
        Ok(r.bytes()
            .await
            .map_err(|e| e.without_url().to_string())?
            .to_vec())
    }

    async fn rpc(&self, url: &str, method: &str, params: Value) -> Result<Value, String> {
        for attempt in 0..4 {
            let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
            let r = self.web.post(url).json(&body).send().await;
            match r {
                Ok(r) if r.status().is_success() => {
                    let v: Value = r.json().await.map_err(|e| e.without_url().to_string())?;
                    if let Some(e) = v.get("error") {
                        return Err(format!("{method}: {e}"));
                    }
                    return Ok(v["result"].clone());
                }
                Ok(r) if attempt < 3 => {
                    eprintln!("  {method}: HTTP {}, again", r.status());
                }
                Ok(r) => return Err(format!("{method}: HTTP {}", r.status())),
                Err(e) if attempt < 3 => eprintln!("  {method}: {}, again", e.without_url()),
                Err(e) => return Err(format!("{method}: {}", e.without_url())),
            }
            tokio::time::sleep(Duration::from_secs(2 << attempt)).await;
        }
        unreachable!()
    }

    async fn tron_post(&self, url: &str, body: Value) -> Result<Value, String> {
        for attempt in 0..4 {
            // Under the keyed limit (3 a second) when walking past decided blocks.
            tokio::time::sleep(Duration::from_millis(500)).await;
            let mut req = self.web.post(url).json(&body);
            if let Some(k) = env_key("CT_TRONGRID_KEY") {
                req = req.header("TRON-PRO-API-KEY", k);
            }
            match req.send().await {
                Ok(r) if r.status().is_success() => {
                    return r.json().await.map_err(|e| e.without_url().to_string());
                }
                // A key asked too fast is locked out for 30 s (DATA_SOURCES).
                Ok(r) if attempt < 3 && r.status().as_u16() == 429 => {
                    eprintln!("  TronGrid: HTTP 429, again in 35 s");
                    tokio::time::sleep(Duration::from_secs(35)).await;
                    continue;
                }
                Ok(r) if attempt < 3 => eprintln!("  TronGrid: HTTP {}, again", r.status()),
                Ok(r) => return Err(format!("TronGrid: HTTP {}", r.status())),
                Err(e) if attempt < 3 => eprintln!("  TronGrid: {}, again", e.without_url()),
                Err(e) => return Err(format!("TronGrid: {}", e.without_url())),
            }
            tokio::time::sleep(Duration::from_secs(2 << attempt)).await;
        }
        unreachable!()
    }
}

fn hex_u64(v: &Value) -> Option<u64> {
    u64::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

/// A transfer found in a block: transaction, recipient, token.
type Found = (String, Address, Option<Address>);

/// For each stratum and direction, the first transfer of the block in an order fixed by its
/// hash (a different order for each direction, so the two seldom take the same one).
fn account_picks<const N: usize>(
    height: u64,
    strata: [(&'static str, Vec<Found>); N],
) -> Vec<Pick> {
    let mut out = Vec::new();
    for (stratum, found) in strata {
        for direction in [Direction::Forward, Direction::Backward] {
            let d = dir_name(direction);
            if let Some((tx, to, token)) = found
                .iter()
                .min_by_key(|(tx, to, _)| order(&format!("{height}/{d}/{tx}/{to}")))
            {
                out.push(Pick {
                    stratum,
                    direction,
                    tx: tx.clone(),
                    vout: None,
                    to: Some(to.clone()),
                    token: token.clone(),
                });
            }
        }
    }
    out
}

/// Check a recording live, stopping at the budget (what is left unchecked then is a gap).
async fn timed<Fut: std::future::Future<Output = Verification>>(
    secs: u64,
    stop: Arc<AtomicBool>,
    check: Fut,
) -> (Verification, f64) {
    let start = Instant::now();
    let timer = {
        let stop = stop.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            stop.store(true, Ordering::SeqCst);
        })
    };
    let v = check.await;
    timer.abort();
    (v, start.elapsed().as_secs_f64())
}

/// The admission rule (A.5) on a live check: a wrong fact stops the run; anything left
/// unverified, or the budget running out, keeps the candidate out.
fn admit(v: &Verification, over: bool, budget: u64) -> Result<Option<String>, String> {
    if let Some(f) = v.findings.iter().find(|f| f.severity == Severity::Mismatch) {
        return Err(format!("wrong fact: {}: {}", f.subject, f.detail));
    }
    if over {
        return Ok(Some(format!("checking took more than {budget} s")));
    }
    if let Some(f) = v
        .findings
        .iter()
        .find(|f| f.severity == Severity::Unverified)
    {
        return Ok(Some(format!(
            "unverified ({} facts): {}: {}",
            v.count(Severity::Unverified),
            f.subject,
            f.detail
        )));
    }
    Ok(None)
}

async fn btc_candidate(
    live: &dyn BitcoinProvider,
    a: &dyn ProofSource,
    b: &dyn ProofSource,
    height: u64,
    pick: &Pick,
) -> Result<Outcome, String> {
    let seed = match pick.vout {
        Some(vout) => Seed::Output {
            txid: pick.tx.clone(),
            vout,
        },
        None => Seed::Tx {
            txid: pick.tx.clone(),
        },
    };
    let config = TraceConfig {
        direction: pick.direction,
        max_hops: HOPS,
        max_txs: BTC_TXS,
        check_addresses: true,
        as_of_height: Some(height + BTC_WINDOW),
        max_chain_steps: Some(BTC_CHAIN_STEPS),
        ..Default::default()
    };
    let rec = Recorder::new(live);
    let report =
        match trace_bitcoin(&rec, &NoLabels, seed.clone(), config.clone(), &mut |_| {}).await {
            Ok(r) => r,
            Err(e) => return Ok(Outcome::Excluded(format!("the trace failed: {e}"))),
        };
    let mut recording = rec.into_recording();
    recording.tip_height = config.as_of_height;
    let trace = Trace::Bitcoin {
        seed,
        config,
        recording,
        report,
    };
    if let Some(reason) = pre_admit(&trace).await? {
        return Ok(Outcome::Excluded(reason));
    }
    let Trace::Bitcoin { recording, .. } = &trace else {
        unreachable!()
    };
    let requests = btc_requests(recording);
    if requests as f64 * BTC_SECS_PER_REQUEST > BTC_CHECK_SECS as f64 {
        return Ok(Outcome::Excluded(format!(
            "about {requests} requests to check: about {:.0} s, over the {BTC_CHECK_SECS} s budget",
            requests as f64 * BTC_SECS_PER_REQUEST
        )));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let sources: [&dyn ProofSource; 2] = [a, b];
    let (v, secs) = timed(
        BTC_CHECK_SECS,
        stop.clone(),
        ct_verify::btc::verify_recording_stoppable(
            recording,
            recording.tip_height,
            &sources,
            now_secs(),
            &mut |_| {},
            &stop,
        ),
    )
    .await;
    match admit(&v, stop.load(Ordering::SeqCst), BTC_CHECK_SECS)
        .map_err(|e| quarantine(&trace, e))?
    {
        Some(reason) => Ok(Outcome::Excluded(reason)),
        None => Ok(Outcome::Admitted(Box::new(trace), secs)),
    }
}

async fn account_candidate(
    live: &dyn AccountProvider,
    sources: &[&dyn FactSource],
    height: u64,
    pick: &Pick,
    rule: AllocationRule,
    window: u64,
) -> Result<Outcome, String> {
    let seed = AccountSeed {
        tx_hash: pick.tx.clone(),
        to: pick.to.clone().unwrap(),
        token: pick.token.clone(),
    };
    let as_of = height + window;
    let config = AccountTraceConfig {
        direction: pick.direction,
        max_hops: HOPS,
        max_addresses: ACCOUNT_ADDRESSES,
        max_history: ACCOUNT_HISTORY,
        rule,
        check_addresses: false,
        as_of_height: Some(as_of),
        ..Default::default()
    };
    // The recording holds nothing later than the trace's block (A.4).
    let up_to = UpTo::new(live, as_of);
    let rec = AccountRecorder::new(&up_to);
    let labels = rec.labels(&NoLabels);
    let report = match trace_account(&rec, &labels, seed.clone(), config.clone(), &mut |_| {}).await
    {
        Ok(r) => r,
        Err(e) => return Ok(Outcome::Excluded(format!("the trace failed: {e}"))),
    };
    let mut recording = rec.into_recording();
    recording.tip_height = Some(as_of);
    recording.history_source = Some(up_to.history_source());
    recording.tx_source = Some(up_to.name().to_string());
    let trace = Trace::Account {
        seed,
        config,
        recording,
        report,
    };
    if let Some(reason) = pre_admit(&trace).await? {
        return Ok(Outcome::Excluded(reason));
    }
    let Trace::Account { recording, .. } = &trace else {
        unreachable!()
    };
    let per_tx = if recording.chain == Some(Chain::Tron) {
        TRON_SECS_PER_TX
    } else {
        ETH_SECS_PER_TX
    };
    let n = transactions_to_check(recording);
    if n as f64 * per_tx > ACCOUNT_CHECK_SECS as f64 {
        return Ok(Outcome::Excluded(format!(
            "{n} transactions to check: about {:.0} s, over the {ACCOUNT_CHECK_SECS} s budget",
            n as f64 * per_tx
        )));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (v, secs) = timed(
        ACCOUNT_CHECK_SECS,
        stop.clone(),
        ct_verify::account::verify_account_recording_stoppable(
            recording,
            sources,
            now_secs(),
            &mut |_| {},
            &stop,
        ),
    )
    .await;
    match admit(&v, stop.load(Ordering::SeqCst), ACCOUNT_CHECK_SECS)
        .map_err(|e| quarantine(&trace, e))?
    {
        Some(reason) => Ok(Outcome::Excluded(reason)),
        None => Ok(Outcome::Admitted(Box::new(trace), secs)),
    }
}

/// About how many paced requests a Bitcoin check makes: each transaction, its proof and
/// block, the previous transaction of each of its inputs (for their values), each spend
/// list and address count on both hosts.
fn btc_requests(rec: &ct_trace::testing::Recording) -> usize {
    let prev: std::collections::HashSet<&str> = rec
        .txs
        .values()
        .flat_map(|t| t.inputs.iter().filter_map(|i| i.prev_txid.as_deref()))
        .collect();
    rec.txs.len() * 4 + prev.len() + (rec.outspends.len() + rec.summaries.len()) * 2
}

/// The distinct transactions an account check reads: the trace's own and every row of every
/// history page it recorded.
fn transactions_to_check(rec: &ct_trace::account::testing::AccountRecording) -> usize {
    let mut all: std::collections::HashSet<&str> = rec.txs.keys().map(|k| k.as_str()).collect();
    for page in rec.history.values() {
        all.extend(page.transfers.iter().map(|t| t.tx_hash.as_str()));
        all.extend(page.fees.iter().map(|f| f.tx_hash.as_str()));
    }
    all.len()
}

/// Before the live check: no data errors, the accounting balances, and the trace replays
/// from its recording alone to the same report (a difference is an engine bug: it stops).
async fn pre_admit(t: &Trace) -> Result<Option<String>, String> {
    if let Some(e) = short::data_errors(t).first() {
        if e.contains("raise the history limit") {
            return Ok(Some(format!(
                "the start address has more than {ACCOUNT_HISTORY} movements: nothing is followed"
            )));
        }
        return Ok(Some(format!("a lead stopped on a data error: {e}")));
    }
    let checked = if short::balances(t) {
        short::replay(t).await
    } else {
        Err("the accounting does not balance".into())
    };
    checked.map(|()| None).map_err(|e| quarantine(t, e))
}

/// Keep a trace that stopped the sampler where it can be looked into (outside the set).
fn quarantine(t: &Trace, why: String) -> String {
    let (dir, name) = match t {
        Trace::Bitcoin { seed, .. } => ("bitcoin", seed.txid().to_string()),
        Trace::Account {
            seed, recording, ..
        } => (
            if recording.chain == Some(Chain::Tron) {
                "tron"
            } else {
                "ethereum"
            },
            seed.tx_hash.clone(),
        ),
    };
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/short-traces-quarantine")
        .join(dir)
        .join(format!("{name}.json.gz"));
    short::write_trace(&path, t);
    format!("{why} (kept in {})", path.display())
}

// ---- Bitcoin blocks ----

/// What the frozen classifier needs of a transaction.
struct BlockTx {
    txid: String,
    inputs: usize,
    outputs: Vec<u64>,
    /// Outputs with an address (followed forward from).
    addressed: Vec<bool>,
    coinbase: bool,
}

/// The transactions of a raw block.
fn block_txs(raw: &[u8]) -> Result<Vec<BlockTx>, String> {
    let mut at = 80usize;
    let n = varint(raw, &mut at)?;
    let mut out = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let start = at;
        skip_tx(raw, &mut at)?;
        let tx = ct_verify::btc::raw::parse(&raw[start..at])?;
        out.push(BlockTx {
            coinbase: tx.is_coinbase(),
            txid: tx.txid,
            inputs: tx.inputs.len(),
            addressed: tx
                .outputs
                .iter()
                .map(|o| ct_verify::btc::script::address(&o.script).is_some())
                .collect(),
            outputs: tx.outputs.iter().map(|o| o.value).collect(),
        });
    }
    if at != raw.len() {
        return Err(format!(
            "{} bytes after the last transaction",
            raw.len() - at
        ));
    }
    Ok(out)
}

fn take<'a>(b: &'a [u8], at: &mut usize, n: usize) -> Result<&'a [u8], String> {
    let end = at
        .checked_add(n)
        .filter(|e| *e <= b.len())
        .ok_or("block ends early")?;
    let s = &b[*at..end];
    *at = end;
    Ok(s)
}

fn varint(b: &[u8], at: &mut usize) -> Result<u64, String> {
    Ok(match take(b, at, 1)?[0] {
        0xfd => u16::from_le_bytes(take(b, at, 2)?.try_into().unwrap()) as u64,
        0xfe => u32::from_le_bytes(take(b, at, 4)?.try_into().unwrap()) as u64,
        0xff => u64::from_le_bytes(take(b, at, 8)?.try_into().unwrap()),
        n => n as u64,
    })
}

fn skip_bytes(b: &[u8], at: &mut usize) -> Result<(), String> {
    let n = varint(b, at)? as usize;
    take(b, at, n).map(|_| ())
}

/// Move past one serialized transaction (the parser then checks it in full).
fn skip_tx(b: &[u8], at: &mut usize) -> Result<(), String> {
    take(b, at, 4)?;
    let segwit = b.get(*at) == Some(&0) && b.get(*at + 1) == Some(&1);
    if segwit {
        take(b, at, 2)?;
    }
    let n_in = varint(b, at)?;
    for _ in 0..n_in {
        take(b, at, 36)?;
        skip_bytes(b, at)?;
        take(b, at, 4)?;
    }
    let n_out = varint(b, at)?;
    for _ in 0..n_out {
        take(b, at, 8)?;
        skip_bytes(b, at)?;
    }
    if segwit {
        for _ in 0..n_in {
            let items = varint(b, at)?;
            for _ in 0..items {
                skip_bytes(b, at)?;
            }
        }
    }
    take(b, at, 4).map(|_| ())
}

/// The frozen classifier (A.2): structure only, first match in this order.
fn btc_stratum(height: u64, t: &BlockTx) -> Option<&'static str> {
    if t.coinbase {
        return None;
    }
    let (n_in, n_out) = (t.inputs, t.outputs.len());
    let mut values = t.outputs.clone();
    values.sort_unstable();
    let equal = values
        .chunk_by(|a, b| a == b)
        .filter(|c| c[0] > 0)
        .map(|c| c.len())
        .max()
        .unwrap_or(0);
    let max = values.last().copied().unwrap_or(0);
    let min = values.first().copied().unwrap_or(0);
    if equal >= 5 && n_in >= 5 && (BTC_EQUAL_FROM..=BTC_EQUAL_TO).contains(&height) {
        Some("equal")
    } else if n_in >= 20 && n_out <= 2 {
        Some("consolidation")
    } else if n_out >= 20 {
        Some("batch")
    } else if n_in <= 2 && n_out == 2 && min > 0 && max >= 5 * min {
        Some("peel")
    } else if n_in <= 2 && n_out <= 2 {
        Some("plain")
    } else {
        None
    }
}

/// For each stratum and direction, the first transaction of the block in an order fixed by
/// its id; forward from its first addressed output of at least [`BTC_MIN_SEED`] in an order
/// fixed the same way.
fn btc_picks(height: u64, txs: &[BlockTx]) -> Vec<Pick> {
    let mut out = Vec::new();
    for stratum in ["plain", "peel", "consolidation", "batch", "equal"] {
        for direction in [Direction::Forward, Direction::Backward] {
            let d = dir_name(direction);
            let best = txs
                .iter()
                .filter(|t| btc_stratum(height, t) == Some(stratum))
                .filter_map(|t| {
                    let vout = match direction {
                        Direction::Backward => None,
                        Direction::Forward => Some(
                            (0..t.outputs.len())
                                .filter(|&v| t.addressed[v] && t.outputs[v] >= BTC_MIN_SEED)
                                .min_by_key(|v| order(&format!("{}:{v}", t.txid)))?
                                as u32,
                        ),
                    };
                    Some((order(&format!("{height}/{d}/{}", t.txid)), t, vout))
                })
                .min_by_key(|(k, _, _)| *k);
            if let Some((_, t, vout)) = best {
                out.push(Pick {
                    stratum,
                    direction,
                    tx: t.txid.clone(),
                    vout,
                    to: None,
                    token: None,
                });
            }
        }
    }
    out
}
