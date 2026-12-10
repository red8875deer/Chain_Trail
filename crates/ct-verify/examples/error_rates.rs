//! Build the corpus of the measured error rates (ADR-0035 Part B): read each truth source,
//! list its whole population, draw the cases in a fixed order, and read every chain fact a case
//! is decided on from both mempool.space and blockstream.info, refusing a case where they
//! disagree (B.4). No keys: Bitcoin only.
//!
//! ```sh
//! cargo run -p ct-verify --example error_rates -- wasabi     # CoinJoin detection (about 15 min)
//! cargo run -p ct-verify --example error_rates -- court      # service stops (2 h or more; needs pdftotext)
//! cargo run -p ct-verify --example error_rates -- bitfinex   # busy wallets (1 min)
//! cargo test -p ct-verify --test error_rates                 # then: the rows, the section, the baseline
//! ```
//!
//! Every source document is pinned by its SHA-256 (a changed document stops the run: read it
//! again before using it), every selection rule is a constant here or in ADR-0035, and every
//! population member is either a case or listed with the reason it is not. Labels are off: the
//! engine decides with its heuristics alone.
//!
//! The court part keeps each address's result in the system's temporary folder as it goes
//! (`ct-error-rates-court-<rules>.jsonl`): run it again after a stop (blockstream.info limits
//! long runs) and it carries on; delete the file to start afresh.

#[path = "../tests/error_rates/corpus.rs"]
mod corpus;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::time::Duration;

use corpus::*;
use ct_core::{Address, AddressSummary, Chain, OutputSpend, UtxoTx};
use ct_providers::{BitcoinProvider, Esplora};
use ct_trace::testing::{Recorder, Recording, Replay};
use ct_trace::{Direction, NoLabels, Seed, TraceConfig, trace_bitcoin};
use serde::{Deserialize, Serialize};

/// Cases drawn from the Wasabi 1.x rounds (ADR-0035 B.2).
const WASABI_SAMPLE: usize = 400;
/// Receipts looked at, oldest first, to find the one a court-documented address's trace
/// starts from.
const RECEIPTS_LOOKED_AT: usize = 40;
/// Attempts at reading an address's counts the same from both hosts (busy wallets move).
const COUNT_ATTEMPTS: usize = 4;

/// The trace each court-documented address gets: forward from a receipt, one transaction on,
/// a budget that leaves room for the shape samples of one consolidation (3 × 5), no peel-chain
/// steps outside the budget, address checks on, labels off.
fn court_config() -> TraceConfig {
    TraceConfig {
        direction: Direction::Forward,
        max_hops: 1,
        max_txs: 16,
        check_addresses: true,
        max_chain_steps: Some(0),
        ..Default::default()
    }
}

/// A file the population is read from, pinned by its SHA-256.
struct Pin {
    id: &'static str,
    url: &'static str,
    sha256: &'static str,
    dated: &'static str,
}

const RAW: &str = "https://raw.githubusercontent.com";

/// Wasabi's source (MIT): the coordinator's fee address in `Constants.cs`
/// (`GetCoordinatorAddress`), and `CcjRound.cs`, where the coordinator pays itself there.
const WASABI_FILES: [(Pin, &str); 6] = [
    (
        Pin {
            id: "wasabi-v1.0-constants",
            url: "zkSNACKs/WalletWasabi/3a71200c7de850d7ba9ce0ead8b3e9ee4617a540/WalletWasabi/Helpers/Constants.cs",
            sha256: "5d5fe707cb24ad13573875e03ff55dd6b604d190724461adcc411640c6553594",
            dated: "2018-10-31",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew\"",
    ),
    (
        Pin {
            id: "wasabi-v1.1.6-constants",
            url: "zkSNACKs/WalletWasabi/664ca730f39a96d6ef1058178d3cf056aeb73cd0/WalletWasabi/Helpers/Constants.cs",
            sha256: "a9d1847e530204acfd2e276f3205c9ec7b4e2ae849024b7a8af4e051d314e766",
            dated: "2019-07-07",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew\"",
    ),
    (
        Pin {
            id: "wasabi-v1.1.7-constants",
            url: "zkSNACKs/WalletWasabi/073e381bb3212269baec1396381c8e094f8bc131/WalletWasabi/Helpers/Constants.cs",
            sha256: "57835fd9c11879a85937cd939f2aad0055c276433592942509a2ce7ddf4611a2",
            dated: "2019-09-11",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw\"",
    ),
    (
        Pin {
            id: "wasabi-v1.1.10.3-constants",
            url: "zkSNACKs/WalletWasabi/d018d8278356a57049c9114ed61c82bc9ebb7268/WalletWasabi/Helpers/Constants.cs",
            sha256: "e002d866df6a70f4fd1af8ca9e1b171a2ed83e6498144a1591278f5aacfc1870",
            dated: "2020-03-03",
        },
        "MainNetCoordinatorAddress = new BitcoinWitPubKeyAddress(\"bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw\"",
    ),
    (
        Pin {
            id: "wasabi-v1.1.11-constants",
            url: "zkSNACKs/WalletWasabi/c4e330245bc1cfada1f9a68ea53ead2bda175362/WalletWasabi/Helpers/Constants.cs",
            sha256: "56f29f8967d0943c3bcb2ca800f1f4f13d69e21f9c9a9dac7ada8af51ea17802",
            dated: "2020-04-05",
        },
        "FallBackCoordinatorExtPubKey",
    ),
    (
        Pin {
            id: "wasabi-v1.1.9-ccjround",
            url: "zkSNACKs/WalletWasabi/d0b62b08c3b55bf4ae8adfea302d0861da3cbe49/WalletWasabi/Models/ChaumianCoinJoin/CcjRound.cs",
            sha256: "1878b0e014820d5ffb137289edb9e0369b6dd4010317653b362e3bf00f1de584",
            dated: "2019-09-13",
        },
        "transaction.Outputs.AddWithOptimize(coordinatorFee, coordinatorAddress);",
    ),
];

const FEE_ADDRESSES: [(&str, &str, &str); 2] = [
    (
        "bc1qs604c7jv6amk4cxqlnvuxv26hv3e48cds4m0ew",
        "wasabi-v1.0-constants",
        "v1.0 (2018-10-31) to v1.1.6 (2019-07-07)",
    ),
    (
        "bc1qa24tsgchvuxsaccp8vrnkfd85hrcpafg20kmjw",
        "wasabi-v1.1.7-constants",
        "v1.1.7 (2019-09-11) to v1.1.10.3 (2020-03-03)",
    ),
];

/// The forfeiture complaints (US government works), with the number of Defendant Properties
/// their Attachment A lists.
const DOCUMENTS: [(Pin, u32); 2] = [
    (
        Pin {
            id: "1:20-cv-00606",
            url: "https://www.justice.gov/opa/press-release/file/1253491/download",
            sha256: "1a6b6c8e2da546a5a5bb20d3d1510517bc8c9d7be39c6f6e0ac74b0734da96fc",
            dated: "2020-03-02",
        },
        113,
    ),
    (
        Pin {
            id: "1:20-cv-02396",
            url: "https://www.justice.gov/opa/press-release/file/1310421/dl",
            sha256: "ae493b3bf4181e24ed14a19278046f18f5fd14dd9e801d8cf9679d414427a906",
            dated: "2020-08-27",
        },
        280,
    ),
];

/// What each document says its Defendant Properties are: (document, first, last, class,
/// exchange, where and in which words). Read by hand from the complaints (2026-12-10); every
/// Bitcoin address in Attachment A must fall in a range here, or the run stops.
const SAID: &[(&str, u32, u32, &str, &str, &str)] = &[
    (
        "1:20-cv-00606",
        1,
        34,
        "own",
        "",
        "¶88: \"approximately 18 different clusters, comprised of approximately 200 different BTC addresses (including Defendant Properties 1 through 34 and Defendant Property 91), that received 383.79970162 BTC\"; ¶89: \"From these 18 clusters, the subjects began to layer with peel chains and mix the BTC\"",
    ),
    (
        "1:20-cv-00606",
        35,
        43,
        "own",
        "",
        "¶46: \"Within the many peel chains, multiple BTC address (Defendant Properties 35-43) maintained a balance of BTC traceable to the theft.\"",
    ),
    (
        "1:20-cv-00606",
        44,
        49,
        "account",
        "VCE10",
        "¶89: \"Some of the accounts that received the stolen ETH still maintain a balance of stolen virtual currency and are held at various virtual currency exchanges, including ... VCE10 (Defendant Properties 44-49)\"",
    ),
    (
        "1:20-cv-00606",
        50,
        52,
        "account",
        "VCE3",
        "¶40: \"The account at VCE3 receiving the 264.454103 BTC ($1,818,972.13) (which included Defendant Properties 50 through 52)\"",
    ),
    (
        "1:20-cv-00606",
        53,
        54,
        "account",
        "VCE12",
        "¶89: \"... and VCE12 (Defendant Properties 53 and 54)\"",
    ),
    (
        "1:20-cv-00606",
        55,
        62,
        "account",
        "VCE6",
        "¶44: \"Accounts at VCE5 (Defendant Properties 65-70) and VCE6 (Defendant Properties 55-62) received the bulk of the laundered funds from the hack of The Exchange 1.\"",
    ),
    (
        "1:20-cv-00606",
        63,
        64,
        "account",
        "VCE1",
        "¶39: \"Another account at VCE1 (Defendant Property 63)\"; ¶35: \"one account at VCE1 (Defendant Property 64)\"",
    ),
    (
        "1:20-cv-00606",
        65,
        70,
        "account",
        "VCE5",
        "¶44: \"Accounts at VCE5 (Defendant Properties 65-70) and VCE6 (Defendant Properties 55-62) received the bulk of the laundered funds from the hack of The Exchange 1.\"",
    ),
    (
        "1:20-cv-00606",
        71,
        80,
        "account",
        "VCE8",
        "¶71: \"Li Jiadong's advertisement on another virtual currency exchange (\"VCE8\") ... Li Jiadong maintained multiple addresses on VCE8, consisting of Defendant Properties 71 through 80.\"",
    ),
    (
        "1:20-cv-00606",
        81,
        81,
        "own",
        "",
        "¶33: \"they transferred all 11,000 LTC to LLzTJFu3UcwXRrwaq2gLKnJaWWt3oGHVMK (Defendant Property 81)\"",
    ),
    (
        "1:20-cv-00606",
        82,
        82,
        "account",
        "another exchange (¶83)",
        "¶83: \"into an account at another exchange (Defendant Property 82)\"",
    ),
    (
        "1:20-cv-00606",
        83,
        84,
        "account",
        "VCE7",
        "¶66: \"Tian Yinyin also had an account at VCE7 (Defendant Property 83, which included the deposit address identified as Defendant Property 84), a U.S.-based exchange\"",
    ),
    (
        "1:20-cv-00606",
        85,
        90,
        "account",
        "VCE11",
        "¶89: \"... VCE11 (Defendant Properties 85-90)\"",
    ),
    (
        "1:20-cv-00606",
        91,
        91,
        "own",
        "",
        "¶88: \"approximately 18 different clusters, comprised of approximately 200 different BTC addresses (including Defendant Properties 1 through 34 and Defendant Property 91)\"",
    ),
    (
        "1:20-cv-00606",
        92,
        97,
        "account",
        "VCE4",
        "¶89: \"... VCE 4 (Defendant Properties 92-97)\"",
    ),
    (
        "1:20-cv-00606",
        98,
        111,
        "account",
        "VCE4",
        "¶36: \"The account at VCE4 into which the funds were laundered controlled the addresses listed as Defendant Properties 98 through 111.\"",
    ),
    (
        "1:20-cv-00606",
        112,
        112,
        "account",
        "VCE2",
        "¶41: \"An account at VCE2 (Defendant Property 112) received approximately 406.095468 BTC ($3,408,849.46).\"",
    ),
    (
        "1:20-cv-00606",
        113,
        113,
        "account",
        "VCE9",
        "¶85: \"approximately 5 ETH was deposited into an account at another virtual currency exchange (\"VCE9\") (Defendant Property 113)\"",
    ),
    (
        "1:20-cv-02396",
        1,
        1,
        "account",
        "Exchange 9",
        "¶24: \"The funds associated with transaction ID 6918d31f (\"Defendant Property 1\") are currently frozen at Exchange 9\"",
    ),
    (
        "1:20-cv-02396",
        2,
        3,
        "account",
        "Exchange 4",
        "¶28-29: addresses starting with 0x52cb (\"Defendant Property 2\") and 0xeda8 (\"Defendant Property 3\"); \"Defendant Property 1 and Defendant Property 2 were hosted at a virtual currency exchange (\"Exchange 4\")\"",
    ),
    (
        "1:20-cv-02396",
        4,
        4,
        "account",
        "Exchange 4",
        "¶34: \"Target Actor 1 received Deposit Numbers 2 and 7 ... in another address (\"Defendant Property 4\") held within Target Actor 1's account at Exchange 4.\"",
    ),
    (
        "1:20-cv-02396",
        5,
        5,
        "own",
        "",
        "¶35: \"traced to an intermediary address starting with 0x1016 (\"Defendant Property 5\")\"",
    ),
    (
        "1:20-cv-02396",
        6,
        6,
        "account",
        "Exchange 6",
        "¶35: \"deposited to an account (\"Defendant Property 6\") at a virtual currency exchange (\"Exchange 6\")\"",
    ),
    (
        "1:20-cv-02396",
        8,
        22,
        "own",
        "",
        "¶43: \"Target Actor 1 sent the BTC successfully withdrawn from his Exchange 4 account to a cluster including the bitcoin address beginning with 1BHnp (\"Defendant Property 8\") and approximately 14 additional BTC addresses (\"Defendant Property 9\" through \"Defendant Property 22\").\"",
    ),
    (
        "1:20-cv-02396",
        23,
        23,
        "own",
        "",
        "¶44: \"BTC from cluster 1BHnp ... was sent primarily to three intermediary BTC clusters and then to a BTC address starting with 1DXbM (\"Defendant Property 23\"). Other BTC addresses and clusters associated with cluster 1BHnp sent to address Defendant Property 23 as well, further illustrating common ownership\"",
    ),
    (
        "1:20-cv-02396",
        24,
        24,
        "own",
        "",
        "¶47: \"converted to 0.15012721 BTC and sent to a BTC address starting with bc1qxsafg (\"Defendant Property 24\"). Defendant Property 24 has transacted with cluster 1BHnp\"",
    ),
    (
        "1:20-cv-02396",
        25,
        130,
        "account",
        "Exchange 11",
        "¶51: \"sent the tokens to approximately 106 different accounts (\"Defendant Property 25\" through \"Defendant Property 130\") held at another exchange (\"Exchange 11\")\"",
    ),
    (
        "1:20-cv-02396",
        131,
        163,
        "own",
        "",
        "¶54: \"approximately 208.1268 BTC were withdrawn to four BTC clusters, which contained addresses enumerated as \"Defendant Property 131\" through \"Defendant Property 163.\"\"",
    ),
    (
        "1:20-cv-02396",
        164,
        165,
        "account",
        "Exchange 11",
        "¶55: \"Exchange 10 - Partner 2 owned two accounts (\"Defendant Property 164\" and \"Defendant Property 165\") at Exchange 11.\"",
    ),
    (
        "1:20-cv-02396",
        166,
        168,
        "own",
        "",
        "¶56: \"these two accounts sent approximately 1.9995 BTC to a BTC cluster starting with bc1qkr8m4 (containing addresses enumerated as \"Defendant Property 166\" through \"Defendant Property 168\")\"; ¶57: \"Cluster bc1qkr8m4 sent BTC to one of the four previously mentioned BTC clusters\"",
    ),
    (
        "1:20-cv-02396",
        169,
        169,
        "account",
        "Exchange 11",
        "¶58: \"sent the stolen 144,363.89 USDT to another account (\"Defendant Property 169\") at Exchange 11\"",
    ),
    (
        "1:20-cv-02396",
        170,
        171,
        "own",
        "",
        "¶59: \"were both sent to the same address starting with 0x8bB (\"Defendant Property 170\"). Then the stolen USDT and ETH was sent to an address starting with 0x742 (\"Defendant Property 171\").\"",
    ),
    (
        "1:20-cv-02396",
        172,
        280,
        "own",
        "",
        "¶61: \"These four clusters are connected via cluster 1LEvp (containing \"Defendant Property 172\" through \"Defendant Property 280\") to cluster 1BHnp\"",
    ),
];

/// Bitfinex's own list of its wallets, at the repository's latest commit.
const BITFINEX: Pin = Pin {
    id: "bitfinex-wallets",
    url: "https://raw.githubusercontent.com/bitfinexcom/pub/83d06bdb5f5a2ce05d5ba2db5a426dd44c9f5128/wallets.txt",
    sha256: "1ffb55547342927abf5a6bc5486b8842342f90e9b598489cdf65199fbaa55a55",
    dated: "2022-12-12",
};

#[tokio::main]
async fn main() {
    let what: Vec<String> = std::env::args().skip(1).collect();
    if what.is_empty() {
        eprintln!("usage: error_rates <wasabi|court|bitfinex|all>...");
        std::process::exit(2);
    }
    let b = Builder::new();
    for w in &what {
        let r = match w.as_str() {
            "wasabi" => b.wasabi().await,
            "court" => b.court().await,
            "bitfinex" => b.bitfinex().await,
            "all" => {
                let r = b.bitfinex().await;
                let r = match r {
                    Ok(()) => b.court().await,
                    e => e,
                };
                match r {
                    Ok(()) => b.wasabi().await,
                    e => e,
                }
            }
            other => Err(format!("unknown part {other}")),
        };
        if let Err(e) = r {
            eprintln!("stopped: {e}");
            std::process::exit(1);
        }
    }
}

struct Builder {
    web: reqwest::Client,
    mp: Esplora,
    bs: Esplora,
    /// Confirmed transactions both hosts gave the same (they do not change): read once.
    agreed: std::sync::Mutex<BTreeMap<String, UtxoTx>>,
    /// Spends both hosts gave the same, once every output is spent and confirmed.
    spent: std::sync::Mutex<BTreeMap<String, Vec<OutputSpend>>>,
    /// Counts both hosts gave the same, and when: a count read in the last minutes is used
    /// again when it equals what a trace read (else both hosts are read again).
    counts: std::sync::Mutex<BTreeMap<String, (std::time::Instant, AddressSummary)>>,
}

/// How long agreed counts are reused for checking a trace's reading.
const COUNTS_REUSED: Duration = Duration::from_secs(15 * 60);

/// One entry of mempool.space's address history summary (newest first).
#[derive(Debug, Clone, Deserialize)]
struct SummaryEntry {
    txid: String,
    /// Absent or 0 while unconfirmed.
    #[serde(default)]
    height: Option<u64>,
    value: i64,
}

fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    ct_core::time::format_utc(now)[..10].to_string()
}

fn btc(a: &str) -> Result<Address, String> {
    Address::parse(Chain::Bitcoin, a).map_err(|e| format!("{a}: {e}"))
}

/// The counts the busy-wallet rule and the verifier use (confirmed only).
fn confirmed(s: &AddressSummary) -> (u64, u64, u128, u64, u128) {
    (
        s.tx_count,
        s.received_outputs,
        s.received,
        s.spent_outputs,
        s.spent,
    )
}

fn pays(tx: &UtxoTx, a: &str) -> bool {
    tx.outputs
        .iter()
        .any(|o| o.address.as_ref().is_some_and(|x| x.as_str() == a))
}

fn spends(tx: &UtxoTx, a: &str) -> bool {
    tx.inputs
        .iter()
        .any(|i| i.address.as_ref().is_some_and(|x| x.as_str() == a))
}

impl Builder {
    fn new() -> Self {
        // Slower than the app towards blockstream.info, from which every fact is read once
        // more here, and patient with rate limits.
        let mut config = ct_providers::public_http_config();
        config
            .host_intervals
            .insert("blockstream.info".into(), Duration::from_millis(800));
        config.max_rate_limit_retries = 10;
        let http = ct_providers::HttpClient::new(config).expect("an HTTP client");
        Builder {
            web: reqwest::Client::builder()
                .timeout(Duration::from_secs(180))
                .user_agent("chaintrail-error-rates")
                .build()
                .unwrap(),
            mp: Esplora::mempool_space(http.clone()),
            bs: Esplora::blockstream(http),
            agreed: Default::default(),
            spent: Default::default(),
            counts: Default::default(),
        }
    }

    async fn bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut last = String::new();
        for attempt in 0..4 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(5 * attempt)).await;
            }
            match self.web.get(url).send().await {
                Ok(r) if r.status().is_success() => {
                    return r
                        .bytes()
                        .await
                        .map(|b| b.to_vec())
                        .map_err(|e| format!("{url}: {e}"));
                }
                Ok(r) => last = format!("{url}: HTTP {}", r.status()),
                Err(e) => last = format!("{url}: {e}"),
            }
        }
        Err(last)
    }

    /// A pinned file, refused if it is not the one read when the corpus was designed.
    async fn pinned(&self, url: &str, sha256: &str) -> Result<Vec<u8>, String> {
        let b = self.bytes(url).await?;
        let got = sha256_hex(&b);
        if got != sha256 {
            return Err(format!(
                "{url} changed (SHA-256 {got}, pinned {sha256}): read it again before using it"
            ));
        }
        Ok(b)
    }

    /// The same transaction from both hosts, or why not.
    async fn agreed_tx(&self, txid: &str) -> Result<Result<UtxoTx, String>, String> {
        if let Some(t) = self.agreed.lock().unwrap().get(txid) {
            return Ok(Ok(t.clone()));
        }
        let (a, b) = tokio::join!(retry(|| self.mp.tx(txid)), retry(|| self.bs.tx(txid)));
        let (a, b) = (a?, b?);
        if a == b {
            if a.block.is_some() {
                self.agreed
                    .lock()
                    .unwrap()
                    .insert(txid.to_string(), a.clone());
            }
            Ok(Ok(a))
        } else {
            Ok(Err(format!(
                "transaction {txid}: mempool.space and blockstream.info differ"
            )))
        }
    }

    async fn agreed_outspends(
        &self,
        txid: &str,
    ) -> Result<Result<Vec<OutputSpend>, String>, String> {
        if let Some(s) = self.spent.lock().unwrap().get(txid) {
            return Ok(Ok(s.clone()));
        }
        let (a, b) = tokio::join!(
            retry(|| self.mp.outspends(txid)),
            retry(|| self.bs.outspends(txid))
        );
        let (a, b) = (a?, b?);
        Ok(if a == b {
            if a.iter().all(|s| s.spent && s.block.is_some()) {
                self.spent
                    .lock()
                    .unwrap()
                    .insert(txid.to_string(), a.clone());
            }
            Ok(a)
        } else {
            Err(format!(
                "spends of {txid}: mempool.space and blockstream.info differ"
            ))
        })
    }

    /// An address's counts as both hosts give them (confirmed counts equal), read again a few
    /// times while a busy address moves.
    async fn agreed_summary(&self, a: &Address) -> Result<Result<AddressSummary, String>, String> {
        let mut last = String::new();
        for attempt in 0..COUNT_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(20)).await;
            }
            let (x, y) = tokio::join!(
                retry(|| self.mp.address_summary(a)),
                retry(|| self.bs.address_summary(a))
            );
            let (x, y) = (x?, y?);
            if confirmed(&x) == confirmed(&y) {
                self.counts.lock().unwrap().insert(
                    a.as_str().to_string(),
                    (std::time::Instant::now(), x.clone()),
                );
                return Ok(Ok(x));
            }
            last = format!(
                "counts of {a}: mempool.space {:?}, blockstream.info {:?}",
                confirmed(&x),
                confirmed(&y)
            );
        }
        Ok(Err(last))
    }

    /// Every transaction in an address's history, oldest first, with its net value to the
    /// address: mempool.space's history summary (newest 5,000), then its paged history for
    /// older ones; the count must be the one both hosts give.
    async fn history(
        &self,
        a: &Address,
        tx_count: u64,
    ) -> Result<Vec<(SummaryEntry, Option<UtxoTx>)>, String> {
        let url = format!("https://mempool.space/api/address/{a}/txs/summary");
        let list: Vec<SummaryEntry> =
            serde_json::from_slice(&self.bytes(&url).await?).map_err(|e| format!("{url}: {e}"))?;
        // Confirmed only, as the counts are.
        let list: Vec<SummaryEntry> = list
            .into_iter()
            .filter(|e| e.height.unwrap_or(0) > 0)
            .collect();
        let mut seen: BTreeSet<String> = list.iter().map(|e| e.txid.clone()).collect();
        let mut out: Vec<(SummaryEntry, Option<UtxoTx>)> =
            list.into_iter().map(|e| (e, None)).collect();
        while (out.len() as u64) < tx_count {
            let last = out.last().map(|(e, _)| e.txid.clone());
            let page = retry(|| self.mp.address_txs(a, last.as_deref())).await?;
            if page.is_empty() {
                break;
            }
            let mut new = 0;
            for t in page {
                if !seen.insert(t.txid.clone()) {
                    continue;
                }
                new += 1;
                let inn: i64 = t
                    .inputs
                    .iter()
                    .filter(|i| i.address.as_ref() == Some(a))
                    .map(|i| i.value as i64)
                    .sum();
                let outv: i64 = t
                    .outputs
                    .iter()
                    .filter(|o| o.address.as_ref() == Some(a))
                    .map(|o| o.value as i64)
                    .sum();
                let height = t.block.as_ref().map(|b| b.height);
                out.push((
                    SummaryEntry {
                        txid: t.txid.clone(),
                        height,
                        value: outv - inn,
                    },
                    Some(t),
                ));
            }
            if new == 0 {
                break;
            }
            eprintln!("  {a}: {} of {tx_count} transactions listed", out.len());
        }
        if out.len() as u64 != tx_count {
            return Err(format!(
                "{a}: {} transactions listed, both hosts count {tx_count}",
                out.len()
            ));
        }
        out.reverse();
        Ok(out)
    }

    // ---- CoinJoin detection: Wasabi 1.x rounds ----

    async fn wasabi(&self) -> Result<(), String> {
        let mut sources = Vec::new();
        for (pin, needle) in &WASABI_FILES {
            let url = format!("{RAW}/{}", pin.url);
            let b = self.pinned(&url, pin.sha256).await?;
            if !String::from_utf8_lossy(&b).contains(needle) {
                return Err(format!("{url} does not contain {needle}"));
            }
            sources.push(SourceFile {
                id: pin.id.into(),
                url,
                sha256: pin.sha256.into(),
                dated: pin.dated.into(),
            });
        }
        let mut population = Vec::new();
        for (address, _, _) in FEE_ADDRESSES {
            let a = btc(address)?;
            let s = self.agreed_summary(&a).await??;
            eprintln!("{address}: {} transactions", s.tx_count);
            let hist = self.history(&a, s.tx_count).await?;
            let net: i128 = hist.iter().map(|(e, _)| e.value as i128).sum();
            if net != s.received as i128 - s.spent as i128 {
                return Err(format!(
                    "{address}: the history adds up to {net} sats, both hosts say {}",
                    s.received as i128 - s.spent as i128
                ));
            }
            for (e, tx) in hist {
                let pays_it = if e.value > 0 {
                    true
                } else {
                    let tx = match tx {
                        Some(t) => t,
                        None => retry(|| self.mp.tx(&e.txid)).await?,
                    };
                    pays(&tx, address)
                };
                population.push(HistoryTx {
                    txid: e.txid,
                    height: e.height.unwrap_or(0),
                    address: address.to_string(),
                    pays: pays_it,
                });
            }
        }
        let mut order: Vec<&HistoryTx> = population.iter().filter(|h| h.pays).collect();
        order.sort_by_key(|h| draw_order("wasabi", &h.txid));
        order.dedup_by_key(|h| h.txid.clone());
        let mut drawn = Vec::new();
        let mut txs = BTreeMap::new();
        for h in order {
            if txs.len() == WASABI_SAMPLE {
                break;
            }
            let reason = match self.agreed_tx(&h.txid).await? {
                Err(e) => Some(format!("data disagreement: {e}")),
                Ok(t) if !pays(&t, &h.address) => {
                    Some("does not pay the fee address (both hosts)".to_string())
                }
                Ok(t) => {
                    let c = compact(&t);
                    if expand(&c) != t {
                        return Err(format!("{}: the compact form loses data", t.txid));
                    }
                    txs.insert(t.txid.clone(), c);
                    None
                }
            };
            if drawn.len() % 25 == 0 {
                eprintln!("  drawn {}, admitted {}", drawn.len(), txs.len());
            }
            drawn.push(Drawn {
                txid: h.txid.clone(),
                excluded: reason,
            });
        }
        let corpus = WasabiCorpus {
            read: today(),
            sources,
            fee_addresses: FEE_ADDRESSES
                .iter()
                .map(|(a, s, r)| FeeAddress {
                    address: a.to_string(),
                    source: s.to_string(),
                    releases: r.to_string(),
                })
                .collect(),
            population,
            sample_size: WASABI_SAMPLE,
            drawn,
            txs,
        };
        let sha = write_gz(WASABI, &corpus);
        eprintln!(
            "wasabi: {} in the population, {} drawn, {} admitted; {WASABI} {sha}",
            corpus.population.len(),
            corpus.drawn.len(),
            corpus.txs.len()
        );
        Ok(())
    }

    // ---- Service stops at court-documented addresses ----

    async fn court(&self) -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("ct-error-rates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut documents = Vec::new();
        let mut population = Vec::new();
        for (pin, count) in &DOCUMENTS {
            let pdf = self.pinned(pin.url, pin.sha256).await?;
            let path = dir.join(format!("{}.pdf", pin.sha256));
            std::fs::write(&path, &pdf).map_err(|e| e.to_string())?;
            let out = std::process::Command::new("pdftotext")
                .arg("-layout")
                .arg(&path)
                .arg("-")
                .output()
                .map_err(|e| format!("pdftotext (poppler-utils) is needed: {e}"))?;
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            let listed = attachment_a(&text, *count).map_err(|e| format!("{}: {e}", pin.id))?;
            for (dp, entry) in listed {
                let address = Address::parse(Chain::Bitcoin, &entry)
                    .ok()
                    .map(|a| a.as_str().to_string());
                let said = SAID
                    .iter()
                    .find(|(d, from, to, ..)| *d == pin.id && (*from..=*to).contains(&dp));
                if address.is_some() && said.is_none() {
                    return Err(format!(
                        "{} DP{dp} is a Bitcoin address the table does not describe: read the document",
                        pin.id
                    ));
                }
                population.push(Property {
                    doc: pin.id.into(),
                    dp,
                    listed: entry,
                    address,
                    class: said.map(|s| s.3.to_string()),
                    entity: said.filter(|s| !s.4.is_empty()).map(|s| s.4.to_string()),
                    said: said.map(|s| s.5.to_string()),
                });
            }
            documents.push(SourceFile {
                id: pin.id.into(),
                url: pin.url.into(),
                sha256: pin.sha256.into(),
                dated: pin.dated.into(),
            });
        }
        let _ = std::fs::remove_dir_all(&dir);
        // Each property's result is kept as soon as it is known, so a run stopped (a host's
        // rate limit) goes on where it stopped; the file is tied to the documents and rules.
        let progress = progress_path(&documents);
        let mut done: BTreeMap<String, Progress> = BTreeMap::new();
        if let Ok(text) = std::fs::read_to_string(&progress) {
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                let d: Progress = serde_json::from_str(line).map_err(|e| e.to_string())?;
                done.insert(d.key.clone(), d);
            }
            eprintln!("{}: {} properties done", progress.display(), done.len());
        }
        for p in &population {
            let Some(address) = &p.address else {
                continue;
            };
            if done.contains_key(&p.key()) {
                continue;
            }
            eprintln!(
                "{} ({}): {address}",
                p.key(),
                p.class.as_deref().unwrap_or("?")
            );
            let d = match self.court_case(p, address).await? {
                Ok((case, recording)) => {
                    eprintln!("  {}: {}", case.chosen_by, case.recorded);
                    Progress {
                        key: p.key(),
                        case: Some(case),
                        txs: recording
                            .txs
                            .values()
                            .map(|t| (t.txid.clone(), compact(t)))
                            .collect(),
                        outspends: recording.outspends,
                        excluded: None,
                    }
                }
                Err(reason) => {
                    eprintln!("  left out: {reason}");
                    Progress {
                        key: p.key(),
                        case: None,
                        txs: BTreeMap::new(),
                        outspends: BTreeMap::new(),
                        excluded: Some(reason),
                    }
                }
            };
            let mut line = serde_json::to_string(&d).map_err(|e| e.to_string())?;
            line.push('\n');
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&progress)
                .and_then(|mut f| f.write_all(line.as_bytes()))
                .map_err(|e| format!("{}: {e}", progress.display()))?;
            done.insert(d.key.clone(), d);
        }
        // File the results in the population's order: the pool keeps the first reading of
        // each transaction and spend; a case that read one differently keeps its own.
        let mut cases = Vec::new();
        let mut excluded = Vec::new();
        let mut pool = Pool::default();
        for p in &population {
            if p.address.is_none() {
                excluded.push(Exclusion {
                    key: p.key(),
                    reason: "not a Bitcoin address".into(),
                });
                continue;
            }
            let d = done
                .remove(&p.key())
                .ok_or(format!("{}: no result", p.key()))?;
            match (d.case, d.excluded) {
                (Some(mut case), None) => {
                    for (k, c) in d.txs {
                        match pool.txs.get(&k) {
                            Some(old) if *old != c => {
                                case.own_txs.insert(k, c);
                            }
                            Some(_) => {}
                            None => {
                                pool.txs.insert(k, c);
                            }
                        }
                    }
                    for (k, sp) in d.outspends {
                        match pool.outspends.get(&k) {
                            Some(old) if *old != sp => {
                                case.own_outspends.insert(k, sp);
                            }
                            Some(_) => {}
                            None => {
                                pool.outspends.insert(k, sp);
                            }
                        }
                    }
                    cases.push(case);
                }
                (None, Some(reason)) => excluded.push(Exclusion {
                    key: p.key(),
                    reason,
                }),
                _ => return Err(format!("{}: neither a case nor left out", p.key())),
            }
        }
        let corpus = CourtCorpus {
            read: today(),
            documents,
            population,
            cases,
            excluded,
            pool,
        };
        let sha = write_gz(COURT, &corpus);
        eprintln!(
            "court: {} properties, {} cases, {} left out; {COURT} {sha}",
            corpus.population.len(),
            corpus.cases.len(),
            corpus.excluded.len()
        );
        Ok(())
    }

    /// The case for one court-documented address: `Ok(Err(reason))` when it is left out.
    async fn court_case(
        &self,
        p: &Property,
        address: &str,
    ) -> Result<Result<(CourtCase, Recording), String>, String> {
        let a = btc(address)?;
        // A busy address can move while its history is read: read both again.
        let mut hist = None;
        let mut last = String::new();
        for _attempt in 0..3 {
            let s = match self.agreed_summary(&a).await? {
                Ok(s) => s,
                Err(e) => return Ok(Err(format!("data disagreement: {e}"))),
            };
            if s.tx_count == 0 {
                return Ok(Err("never used: no transaction".into()));
            }
            if s.spent_outputs == 0 {
                return Ok(Err(
                    "never spent: nothing it received was spent, so no trace can pass it".into(),
                ));
            }
            match self.history(&a, s.tx_count).await {
                Ok(h) => {
                    hist = Some(h);
                    break;
                }
                Err(e) => {
                    last = e;
                    eprintln!("  again: {last}");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
        let Some(hist) = hist else {
            return Ok(Err(format!("history not read whole: {last}")));
        };
        // The receipt to trace from: the oldest that pays the address without spending from it,
        // whose coin there was spent, and whose largest output is that coin (the engine
        // follows the largest first, so the address is decided before the budget goes to the
        // sender's other outputs); else the oldest such receipt whatever its size.
        let mut largest = None;
        let mut first = None;
        for (e, _) in hist
            .iter()
            .filter(|(e, _)| e.value > 0)
            .take(RECEIPTS_LOOKED_AT)
        {
            let tx = match self.agreed_tx(&e.txid).await? {
                Ok(t) => t,
                Err(d) => return Ok(Err(format!("data disagreement: {d}"))),
            };
            if spends(&tx, address) || !pays(&tx, address) {
                continue;
            }
            let spent = match self.agreed_outspends(&e.txid).await? {
                Ok(s) => s,
                Err(d) => return Ok(Err(format!("data disagreement: {d}"))),
            };
            let mine: Vec<_> = tx
                .outputs
                .iter()
                .filter(|o| o.address.as_ref() == Some(&a))
                .collect();
            let all_spent = mine.iter().all(|o| {
                spent
                    .get(o.index as usize)
                    .is_some_and(|s| s.spent && s.block.is_some())
            });
            if !all_spent {
                continue;
            }
            let top = tx
                .outputs
                .iter()
                .filter(|o| o.script_type.is_spendable())
                .map(|o| o.value)
                .max()
                .unwrap_or(0);
            first.get_or_insert(e.txid.clone());
            if mine.iter().any(|o| o.value == top) {
                largest = Some(e.txid.clone());
                break;
            }
        }
        let (deposit, chosen_by) = match (largest, first) {
            (Some(t), _) => (t, "oldest spent receipt where it is the largest output"),
            (None, Some(t)) => (t, "oldest spent receipt (never the largest output)"),
            (None, None) => {
                return Ok(Err(format!(
                    "none of its first {RECEIPTS_LOOKED_AT} receipts was spent"
                )));
            }
        };
        let seed = Seed::Tx {
            txid: deposit.clone(),
        };
        let config = court_config();
        let live = ct_providers::default_bitcoin_provider().map_err(|e| e.to_string())?;
        let mut last = String::new();
        for _attempt in 0..3 {
            let rec = Recorder::new(&live);
            let report = trace_bitcoin(&rec, &NoLabels, seed.clone(), config.clone(), &mut |_| {})
                .await
                .map_err(|e| format!("{}: the trace failed: {e}", p.key()))?;
            let recording = rec.into_recording();
            if let Err(e) = self.check_recording(&recording).await? {
                last = e;
                eprintln!("  again: {last}");
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
            // The recording alone must give the same trace.
            let replay = Replay::new(recording.clone());
            let again = trace_bitcoin(
                &replay,
                &NoLabels,
                seed.clone(),
                config.clone(),
                &mut |_| {},
            )
            .await
            .map_err(|e| format!("{}: the replay failed: {e}", p.key()))?;
            if !replay.misses().is_empty() {
                return Err(format!(
                    "{}: the recording lacks {:?}",
                    p.key(),
                    replay.misses()
                ));
            }
            if serde_json::to_value(&again).unwrap() != serde_json::to_value(&report).unwrap() {
                return Err(format!(
                    "{}: the replay differs from the live trace",
                    p.key()
                ));
            }
            let spending = spending_of(&recording, &deposit, address);
            let decided = at_address(&report, address, &deposit, &spending);
            for t in recording.txs.values() {
                if expand(&compact(t)) != *t {
                    return Err(format!("{}: the compact form loses data", t.txid));
                }
            }
            let case = CourtCase {
                doc: p.doc.clone(),
                dp: p.dp,
                address: address.to_string(),
                deposit: deposit.clone(),
                chosen_by: chosen_by.to_string(),
                seed,
                config,
                txs: recording.txs.keys().cloned().collect(),
                outspends: recording.outspends.keys().cloned().collect(),
                summaries: recording.summaries.clone(),
                own_txs: BTreeMap::new(),
                own_outspends: BTreeMap::new(),
                recorded: decided.describe(),
            };
            return Ok(Ok((case, recording)));
        }
        Ok(Err(format!("data disagreement: {last}")))
    }

    /// Every fact a recording holds, read again from both hosts: all three must agree.
    async fn check_recording(&self, r: &Recording) -> Result<Result<(), String>, String> {
        for (txid, t) in &r.txs {
            match self.agreed_tx(txid).await? {
                Ok(x) if x == *t => {}
                Ok(_) => return Ok(Err(format!("transaction {txid} changed since it was read"))),
                Err(e) => return Ok(Err(e)),
            }
        }
        for (txid, s) in &r.outspends {
            match self.agreed_outspends(txid).await? {
                Ok(x) if x == *s => {}
                Ok(_) => {
                    return Ok(Err(format!(
                        "spends of {txid} changed since they were read"
                    )));
                }
                Err(e) => return Ok(Err(e)),
            }
        }
        for (addr, s) in &r.summaries {
            let recent = self
                .counts
                .lock()
                .unwrap()
                .get(addr)
                .filter(|(at, _)| at.elapsed() < COUNTS_REUSED)
                .map(|(_, x)| confirmed(x) == confirmed(s));
            if recent == Some(true) {
                continue;
            }
            let a = btc(addr)?;
            match self.agreed_summary(&a).await? {
                Ok(x) if confirmed(&x) == confirmed(s) => {}
                Ok(x) => {
                    return Ok(Err(format!(
                        "counts of {addr} moved: {:?} when traced, {:?} now",
                        confirmed(s),
                        confirmed(&x)
                    )));
                }
                Err(e) => return Ok(Err(e)),
            }
        }
        Ok(Ok(()))
    }
}

/// One property's result, kept while the court part runs.
#[derive(Serialize, Deserialize)]
struct Progress {
    key: String,
    case: Option<CourtCase>,
    txs: BTreeMap<String, CTx>,
    outspends: BTreeMap<String, Vec<OutputSpend>>,
    excluded: Option<String>,
}

/// Where the court part keeps its results while it runs: named by the documents and the rules
/// the cases are made by, so a changed rule or document starts afresh.
fn progress_path(documents: &[SourceFile]) -> std::path::PathBuf {
    let mut basis = serde_json::to_string(&court_config()).unwrap();
    for d in documents {
        basis.push_str(&d.sha256);
    }
    basis.push_str(&format!("{RECEIPTS_LOOKED_AT}/{COUNT_ATTEMPTS}/v1"));
    std::env::temp_dir().join(format!(
        "ct-error-rates-court-{}.jsonl",
        &sha256_hex(basis.as_bytes())[..16]
    ))
}

impl Builder {
    // ---- Busy-wallet detection: Bitfinex's list ----

    async fn bitfinex(&self) -> Result<(), String> {
        let bytes = self.pinned(BITFINEX.url, BITFINEX.sha256).await?;
        let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
        let mut population = Vec::new();
        let mut cases = Vec::new();
        let mut excluded = Vec::new();
        for (k, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let n = k + 1;
            population.push(WalletLine {
                line: n,
                text: line.to_string(),
            });
            let key = format!("line {n}");
            let Some((addr, label)) = line.split_once(" - ") else {
                excluded.push(Exclusion {
                    key,
                    reason: "no address and label".into(),
                });
                continue;
            };
            let label = label.trim();
            let lower = label.to_lowercase();
            // Wallets on the Bitcoin chain: bitcoin itself and the Omni Layer (tokens carried by
            // Bitcoin transactions). Bitcoin Cash, Bitcoin SV and Liquid share address formats
            // but are other chains.
            let holds = if lower.starts_with("btc ") {
                "bitcoin"
            } else if lower.contains("omni") {
                "Omni Layer tokens"
            } else {
                excluded.push(Exclusion {
                    key,
                    reason: format!("another chain ({label})"),
                });
                continue;
            };
            let role = if lower.contains(" hot ") {
                "hot"
            } else if lower.contains(" cold ") {
                "cold"
            } else {
                excluded.push(Exclusion {
                    key,
                    reason: format!("no hot or cold mark ({label})"),
                });
                continue;
            };
            let a = match Address::parse(Chain::Bitcoin, addr.trim()) {
                Ok(a) => a,
                Err(e) => {
                    excluded.push(Exclusion {
                        key,
                        reason: format!("not a Bitcoin address: {e}"),
                    });
                    continue;
                }
            };
            match self.agreed_summary(&a).await? {
                Ok(summary) => {
                    eprintln!("{a} ({role}, {holds}): {:?}", confirmed(&summary));
                    cases.push(BusyCase {
                        line: n,
                        address: a.as_str().to_string(),
                        role: role.into(),
                        holds: holds.into(),
                        summary,
                    });
                }
                Err(e) => excluded.push(Exclusion {
                    key,
                    reason: format!("data disagreement: {e}"),
                }),
            }
        }
        let corpus = BitfinexCorpus {
            read: today(),
            source: SourceFile {
                id: BITFINEX.id.into(),
                url: BITFINEX.url.into(),
                sha256: BITFINEX.sha256.into(),
                dated: BITFINEX.dated.into(),
            },
            population,
            cases,
            excluded,
        };
        let sha = write_gz(corpus::BITFINEX, &corpus);
        eprintln!(
            "bitfinex: {} lines, {} cases; {} {sha}",
            corpus.population.len(),
            corpus.cases.len(),
            corpus::BITFINEX
        );
        Ok(())
    }
}

/// Attachment A's entries ("Funds associated with the following virtual currency addresses and
/// accounts"), numbered 1 to `count`, from the complaint's text.
fn attachment_a(text: &str, count: u32) -> Result<Vec<(u32, String)>, String> {
    let start = text
        .find("PROPERTY TO BE FORFEITED")
        .ok_or("no \"PROPERTY TO BE FORFEITED\"")?;
    let mut out = Vec::new();
    for line in text[start..].lines() {
        let t = line.trim();
        let Some((n, rest)) = t.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(n) = n.parse::<u32>() else {
            continue;
        };
        if n != out.len() as u32 + 1 {
            continue;
        }
        out.push((n, rest.trim().to_string()));
    }
    if out.len() as u32 != count {
        return Err(format!(
            "Attachment A: {} entries read, the complaint lists {count}",
            out.len()
        ));
    }
    Ok(out)
}

/// The HTTP client retries rate limits and server errors; a few more tries for the rest, and
/// long pauses when a host still refuses (free hosts limit over long windows).
async fn retry<T, F, Fut>(mut f: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, ct_providers::ProviderError>>,
{
    let mut last = String::new();
    let mut limited = 0u64;
    let mut other = 0u64;
    while other < 4 && limited < 6 {
        match f().await {
            Ok(v) => return Ok(v),
            Err(ct_providers::ProviderError::RateLimited(host)) => {
                limited += 1;
                last = format!("rate limited by {host}");
                eprintln!("  {last}: pausing {} s", 120 * limited);
                tokio::time::sleep(Duration::from_secs(120 * limited)).await;
            }
            Err(e) => {
                other += 1;
                last = e.to_string();
                tokio::time::sleep(Duration::from_secs(10 * other)).await;
            }
        }
    }
    Err(last)
}
