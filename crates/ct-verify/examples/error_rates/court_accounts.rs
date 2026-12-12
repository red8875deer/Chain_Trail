//! Deposit-address detection on Ethereum (ADR-0035 B.7): the exchange accounts court
//! documents name, each reached one transfer in by a trace of the app's engine, read through
//! the app's own reader (Alchemy, the user's free key) and checked by "Verify facts" against
//! Infura's and publicnode's nodes (another operator; Infura with the user's free key).
//!
//! A case is an address D a document describes as an account (or a deposit address) at an
//! exchange. A receipt R of D is chosen: the transfer the document gives the amount and date
//! of, where it gives one and exactly one receipt matches; else the oldest receipt of the
//! asset the document names, in the period it gives (else the oldest receipt of any asset).
//! R's sender X is where the trace starts, from the last transfer of that asset into X in a
//! block before R's, so R is the trace's first hop and D is reached one transfer in, never as
//! the trace's start (the start is followed whatever it is).

use super::*;
use ct_providers::AccountProvider;
use ct_trace::account::testing::{AccountRecorder, AccountReplay, UpTo};
use ct_trace::account::{AccountSeed, AccountTraceConfig, trace_account};
use ct_verify::account::FactSource;
use serde_json::{Value, json};

/// The complaint of the Secret Service's 2025 action (Ethereum USDT at OKX).
const DOC_1907: Pin = Pin {
    id: "1:25-cv-01907",
    url: "https://www.justice.gov/usao-dc/media/1403996/dl",
    sha256: "2134aba63aa003b2574401bb7ba94c10fa54970e82131baa747cdba0ebc8ae0b",
    dated: "2025-06-18",
};

/// What the 2020 complaints say of the transfers into their Ethereum accounts (the class,
/// exchange and words are in the court corpus's population). `asset` is what the document
/// says reached the account; `documented` a transfer it gives the amount and date of:
/// `(amount as printed, date, the document's words)`.
struct Said2020 {
    doc: &'static str,
    first: u32,
    last: u32,
    asset: &'static str,
    documented: Option<(&'static str, &'static str, &'static str)>,
}

const SAID_2020: &[Said2020] = &[
    Said2020 {
        doc: "1:20-cv-00606",
        first: 44,
        last: 49,
        asset: "ETH",
        documented: None,
    },
    Said2020 {
        doc: "1:20-cv-00606",
        first: 63,
        last: 63,
        asset: "ETH",
        documented: None,
    },
    Said2020 {
        doc: "1:20-cv-00606",
        first: 82,
        last: 82,
        asset: "ETH",
        documented: None,
    },
    Said2020 {
        doc: "1:20-cv-00606",
        first: 85,
        last: 97,
        asset: "ETH",
        documented: None,
    },
    Said2020 {
        doc: "1:20-cv-00606",
        first: 113,
        last: 113,
        asset: "ETH",
        documented: Some((
            "5",
            "2019-12-04",
            "¶85: \"approximately 5 ETH was deposited into an account at another virtual currency exchange (\"VCE9\") (Defendant Property 113) on December 4, 2019\"",
        )),
    },
    Said2020 {
        doc: "1:20-cv-02396",
        first: 2,
        last: 2,
        asset: "PXG",
        documented: Some((
            "17829785.00",
            "2019-07-01",
            "¶31, Deposit No. 1: PlayGame (PXG), approx. amount 17,829,785.00, deposit time 8:42 (on or about July 1, 2019)",
        )),
    },
    Said2020 {
        doc: "1:20-cv-02396",
        first: 3,
        last: 3,
        asset: "IHT",
        documented: Some((
            "137793.98",
            "2019-07-01",
            "¶31, Deposit No. 3: IHT Real Estate Protocol (IHT), approx. amount 137,793.98, deposit time 13:22 (on or about July 1, 2019)",
        )),
    },
    Said2020 {
        doc: "1:20-cv-02396",
        first: 6,
        last: 6,
        asset: "YEE",
        documented: Some((
            "4342294.43",
            "2019-07-02",
            "¶35: \"The 4,342,294.43 Yee (\"YEE\") ... deposited to an account (\"Defendant Property 6\") at a virtual currency exchange (\"Exchange 6\") on or about July 2, 2019 at 10:29\"",
        )),
    },
    Said2020 {
        doc: "1:20-cv-02396",
        first: 169,
        last: 169,
        asset: "USDT",
        documented: Some((
            "144363.89",
            "",
            "¶58: \"sent the stolen 144,363.89 USDT to another account (\"Defendant Property 169\") at Exchange 11\"",
        )),
    },
];

/// Ethereum properties of the 2020 complaints the court corpus leaves without a class (its rows
/// need only the Bitcoin ones): `(document, DP, class, words)`.
const UNCLASSED_2020: &[(&str, u32, &str, &str)] = &[(
    "1:20-cv-02396",
    7,
    "connected",
    "¶37: \"The 1,963.28 Reputation (\"REP\") stolen from Exchange 3 ... was sent to an address starting with 0x2DB (\"Defendant Property 7\"). Defendant Property 7 also received approximately 41,702 USDT from an account at another virtual currency exchange\"; ¶38–39: its USDT and REP were sent on to Exchanges 8 and 9",
)];

/// Every Ethereum address 1:25-cv-01907 prints in full, with what it says of it.
struct Said1907 {
    address: &'static str,
    id: &'static str,
    class: &'static str,
    entity: &'static str,
    asset: &'static str,
    /// The period the document says the account received deposits in (UTC dates, inclusive).
    period: Option<(&'static str, &'static str)>,
    words: &'static str,
}

const SAID_1907: &[Said1907] = &[
    Said1907 {
        address: "0x7f2de657ab21f269ea8e37eea1a9245af6d2e669",
        id: "¶178",
        class: "account",
        entity: "OKX",
        asset: "USDT",
        period: Some(("2023-03-18", "2023-03-19")),
        words: "¶178: \"Between on or about March 18, 2023, and on or about March 19, 2023, OKX UID 382863414143418999 (one of the 144 OKX accounts) received deposits totaling approximately 361,000 USDT into the deposit address 0x7f2de657ab21f269ea8e37eea1a9245af6d2e669\"",
    },
    Said1907 {
        address: "0x3d60b144585958fcf0887ec7f3e0fa9eaeacb82a",
        id: "¶180",
        class: "account",
        entity: "OKX",
        asset: "USDT",
        period: Some(("2023-01-04", "2023-01-04")),
        words: "¶180: \"On or about January 4, 2023, OKX UID 382867630484239151 (one of the 144 OKX accounts) received deposits totaling nearly 123,000 USDT into deposit address 0x3d60b144585958fcf0887ec7f3e0fa9eaeacb82a\"",
    },
    Said1907 {
        address: "0x6f7b333af41dffe89c10820243327a71d1926b0f",
        id: "¶182",
        class: "account",
        entity: "OKX",
        asset: "USDT",
        period: Some(("2022-12-27", "2023-01-04")),
        words: "¶182: \"Between on or about December 27, 2022, and on or about January 4, 2023, OKX UID 382898616072852403 (one of the 144 OKX accounts) received deposits totaling nearly 3.57 million USDT into deposit address 0x6f7b333af41dffe89c10820243327a71d1926b0f\"",
    },
    Said1907 {
        address: "0xb7306f55e4832b3e687784784cd163519084c0dc",
        id: "¶184",
        class: "account",
        entity: "OKX",
        asset: "USDT",
        period: Some(("2023-05-21", "2023-05-21")),
        words: "¶184: \"On or about May 21, 2023, OKX UID 389726439408283934 (one of the 144 OKX accounts) received deposits totaling over 106,000 USDT into deposit address 0xb7306f55e4832b3e687784784cd163519084c0dc\"",
    },
    Said1907 {
        address: "0x029b12327a9b5b1964d3da841a376c9934d5bbf4",
        id: "¶186",
        class: "account",
        entity: "OKX",
        asset: "USDT",
        period: Some(("2023-05-13", "2023-05-14")),
        words: "¶186: \"Between on or about May 13, 2023, and May 14, 2023, OKX UID 436380439096268783 (one of the 144 OKX accounts) received deposits totaling over 131,000 USDT into deposit address 0x029b12327a9b5b1964d3da841a376c9934d5bbf4\"",
    },
    Said1907 {
        address: "0x517adbbe7ebd0a2096f11fbaa5ed2988844a8d73",
        id: "¶178",
        class: "connected",
        entity: "",
        asset: "",
        period: None,
        words: "¶178, ¶180: the OKX accounts' withdrawals went \"all to address 0x517adbbe7ebd0a2096f11fbaa5ed2988844a8d73\"",
    },
    Said1907 {
        address: "0x732afda0d3e88611a2b2c8ffb0428486619f35a5",
        id: "¶182",
        class: "connected",
        entity: "",
        asset: "",
        period: None,
        words: "¶182: withdrawals \"all to address 0x732afda0d3e88611a2b2c8ffb0428486619f35a5\"",
    },
    Said1907 {
        address: "0xe8b4b6bee0f6b913b847a7b850cc02bbde30d506",
        id: "¶184",
        class: "connected",
        entity: "",
        asset: "",
        period: None,
        words: "¶184: withdrawals \"all to address 0xe8b4b6bee0f6b913b847a7b850cc02bbde30d506\"",
    },
    Said1907 {
        address: "0x150f39c4fc18e05a138dd5d56e35400643bd7cc7",
        id: "¶186",
        class: "connected",
        entity: "",
        asset: "",
        period: None,
        words: "¶186: withdrawals \"all to address 0x150f39c4fc18e05a138dd5d56e35400643bd7cc7\"",
    },
    Said1907 {
        address: "0xf60444fe54ff46ae29053a67e6b0fdd17b15a6b9",
        id: "¶177",
        class: "connected",
        entity: "",
        asset: "",
        period: None,
        words: "¶177: \"Among the addresses in Intermediary Group 2 are two addresses ... These two addresses received over $1.1 billion in funds over their lifetime\" (a \"primary consolidation point\")",
    },
    Said1907 {
        address: "0x0c0996d0c3af2892a7a8fc621eb7347ec9b6b9ac",
        id: "¶177",
        class: "connected",
        entity: "",
        asset: "",
        period: None,
        words: "¶177: \"Among the addresses in Intermediary Group 2 are two addresses ... These two addresses received over $1.1 billion in funds over their lifetime\" (a \"primary consolidation point\")",
    },
    Said1907 {
        address: "0x414f61e4057ea79279e4970cfdad198ebe70092b",
        id: "¶88",
        class: "connected",
        entity: "",
        asset: "",
        period: None,
        words: "¶88–89 (footnote 30): \"one of the 93 Initial Deposit Addresses beginning with 0x414f\"; \"a significant cryptocurrency confidence scam address\"",
    },
];

/// Transactions "Verify facts" may have to read for one case (each is several node calls on
/// Infura, whose free plan is shared with the accuracy gate): a case whose trace read more is
/// left out with the count.
const MAX_TO_CHECK: usize = 400;

/// Receipts of one asset looked at to choose R (oldest first, in the period where one is given).
const RECEIPTS_READ: usize = 1000;

/// One transfer as `alchemy_getAssetTransfers` gives it.
#[derive(Debug, Clone)]
struct Moved {
    hash: String,
    block: u64,
    from: String,
    raw: u128,
    decimals: u8,
    symbol: String,
    /// The token contract (`None`: ether).
    contract: Option<String>,
}

fn hex_u64(v: &Value) -> Option<u64> {
    u64::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

fn hex_u128(v: &Value) -> Option<u128> {
    let s = v.as_str()?.trim_start_matches("0x");
    if s.is_empty() {
        return Some(0);
    }
    u128::from_str_radix(s.trim_start_matches('0').max("0"), 16).ok()
}

fn moved(t: &Value) -> Option<Moved> {
    let raw = &t["rawContract"];
    let contract = raw["address"].as_str().map(|s| s.to_lowercase());
    Some(Moved {
        hash: t["hash"].as_str()?.to_string(),
        block: hex_u64(&t["blockNum"])?,
        from: t["from"].as_str()?.to_lowercase(),
        raw: hex_u128(&raw["value"])?,
        decimals: hex_u64(&raw["decimal"]).unwrap_or(18) as u8,
        symbol: t["asset"].as_str().unwrap_or_default().to_string(),
        contract: if t["category"] == "erc20" {
            contract
        } else {
            None
        },
    })
}

/// The printed amount at its printed precision: `raw` (base units of `decimals`) rounded to
/// that many decimals equals it.
fn amount_matches(raw: u128, decimals: u8, printed: &str) -> bool {
    let (int, frac) = printed.split_once('.').unwrap_or((printed, ""));
    let places = frac.len() as u32;
    if places > decimals as u32 {
        return false;
    }
    let Ok(want) = format!("{int}{frac}").parse::<u128>() else {
        return false;
    };
    let unit = 10u128.pow(decimals as u32 - places);
    // Round half up to `places` decimals.
    (raw + unit / 2) / unit == want
}

/// Unix seconds of a UTC date's start (`YYYY-MM-DD`).
fn day_start(date: &str) -> u64 {
    let n: Vec<i64> = date
        .split('-')
        .map(|x| x.parse().expect("a date"))
        .collect();
    let (y, m, d) = (n[0], n[1], n[2]);
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (days * 86_400) as u64
}

impl Builder {
    async fn alchemy(&self, key: &str, method: &str, params: Value) -> Result<Value, String> {
        let url = format!("https://eth-mainnet.g.alchemy.com/v2/{key}");
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut last = String::new();
        for attempt in 0..6u64 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(3 * attempt)).await;
            }
            match self.web.post(&url).json(&body).send().await {
                Ok(r) if r.status().is_success() => {
                    let v: Value = r.json().await.map_err(|e| e.without_url().to_string())?;
                    if let Some(e) = v.get("error") {
                        last = format!("Alchemy: {e}");
                        continue;
                    }
                    return Ok(v["result"].clone());
                }
                Ok(r) => last = format!("Alchemy: HTTP {}", r.status()),
                Err(e) => last = format!("Alchemy: {}", e.without_url()),
            }
        }
        Err(last)
    }

    /// Transfers of one asset (`contract`; `None`: ether, sent and internal) to `to`, in
    /// blocks `from..=to_block`, oldest or newest first, at most `max`.
    #[allow(clippy::too_many_arguments)]
    async fn transfers_to(
        &self,
        key: &str,
        to: &str,
        contract: Option<&str>,
        from_block: u64,
        to_block: u64,
        newest_first: bool,
        max: usize,
    ) -> Result<Vec<Moved>, String> {
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut p = json!({
                "fromBlock": format!("0x{from_block:x}"),
                "toBlock": format!("0x{to_block:x}"),
                "toAddress": to,
                "withMetadata": true,
                "excludeZeroValue": true,
                "order": if newest_first { "desc" } else { "asc" },
                "maxCount": "0x3e8",
            });
            match contract {
                // Any token.
                Some("") => p["category"] = json!(["erc20"]),
                Some(c) => {
                    p["category"] = json!(["erc20"]);
                    p["contractAddresses"] = json!([c]);
                }
                None => p["category"] = json!(["external", "internal"]),
            }
            if let Some(k) = &page {
                p["pageKey"] = json!(k);
            }
            let r = self
                .alchemy(key, "alchemy_getAssetTransfers", json!([p]))
                .await?;
            for t in r["transfers"].as_array().into_iter().flatten() {
                if let Some(m) = moved(t) {
                    out.push(m);
                }
            }
            page = r["pageKey"].as_str().map(|s| s.to_string());
            if page.is_none() || out.len() >= max {
                break;
            }
        }
        out.truncate(max);
        Ok(out)
    }

    /// Every token (contract, symbol) `to` ever received, and whether it received ether.
    async fn assets_received(&self, key: &str, to: &str, tip: u64) -> Result<Vec<Moved>, String> {
        let p = json!([{
            "fromBlock": "0x0",
            "toBlock": format!("0x{tip:x}"),
            "toAddress": to,
            "withMetadata": true,
            "excludeZeroValue": true,
            "order": "asc",
            "maxCount": "0x3e8",
            "category": ["external", "internal", "erc20"],
        }]);
        let r = self.alchemy(key, "alchemy_getAssetTransfers", p).await?;
        Ok(r["transfers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(moved)
            .collect())
    }

    /// The first block at or after a Unix time (binary search on block times).
    async fn block_at(&self, key: &str, time: u64, tip: u64) -> Result<u64, String> {
        let (mut lo, mut hi) = (0u64, tip);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let b = self
                .alchemy(
                    key,
                    "eth_getBlockByNumber",
                    json!([format!("0x{mid:x}"), false]),
                )
                .await?;
            let t = hex_u64(&b["timestamp"]).ok_or("a block without a time")?;
            if t < time {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Ok(lo)
    }

    pub(super) async fn court_accounts(&self) -> Result<(), String> {
        let key = std::env::var("CT_ALCHEMY_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| k.len() >= 8)
            .ok_or("set CT_ALCHEMY_KEY")?;
        let infura = std::env::var("CT_INFURA_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| k.len() >= 8)
            .ok_or("set CT_INFURA_KEY")?;
        // The 2020 complaints: their properties as the court corpus read them (pinned there).
        let court: CourtCorpus = read_gz(corpus::COURT)?;
        let mut documents = court.documents.clone();
        let mut population = Vec::new();
        for p in &court.population {
            if !p.listed.to_lowercase().starts_with("0x") {
                continue;
            }
            let said = SAID_2020
                .iter()
                .find(|s| s.doc == p.doc && (s.first..=s.last).contains(&p.dp));
            // The court corpus classes the properties its Bitcoin rows need; the rest of the
            // Ethereum ones here.
            let extra = UNCLASSED_2020
                .iter()
                .find(|(doc, dp, ..)| *doc == p.doc && *dp == p.dp);
            if p.class.is_none() && extra.is_none() {
                return Err(format!("{} DP{}: no class", p.doc, p.dp));
            }
            population.push(AccountProperty {
                doc: p.doc.clone(),
                id: format!("DP{}", p.dp),
                chain: Chain::Ethereum,
                listed: p.listed.clone(),
                class: p
                    .class
                    .clone()
                    .or_else(|| extra.map(|e| e.2.to_string()))
                    .expect("checked"),
                entity: p.entity.clone(),
                asset: said.map(|s| s.asset.to_string()),
                said: p
                    .said
                    .clone()
                    .or_else(|| extra.map(|e| e.3.to_string()))
                    .unwrap_or_default(),
                documented: said.and_then(|s| s.documented.map(|d| d.2.to_string())),
            });
        }
        // 1:25-cv-01907: every Ethereum address it prints must be in the table, and only those.
        let pdf = self.pinned(DOC_1907.url, DOC_1907.sha256).await?;
        let text = pdf_text(&pdf)?;
        let printed: BTreeSet<String> = regex_addresses(&text);
        let table: BTreeSet<String> = SAID_1907.iter().map(|s| s.address.to_string()).collect();
        if printed != table {
            return Err(format!(
                "1:25-cv-01907 prints {printed:?}; the table holds {table:?}"
            ));
        }
        documents.push(SourceFile {
            id: DOC_1907.id.into(),
            url: DOC_1907.url.into(),
            sha256: DOC_1907.sha256.into(),
            dated: DOC_1907.dated.into(),
        });
        for s in SAID_1907 {
            for w in s.words.split(" ... ") {
                let w = w.split('"').nth(1).unwrap_or(w);
                let squeezed = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
                if !w.is_empty() && !squeezed(&text).contains(&squeezed(w)) && s.class == "account"
                {
                    return Err(format!(
                        "1:25-cv-01907 {}: the words are not in it: {w}",
                        s.id
                    ));
                }
            }
            population.push(AccountProperty {
                doc: DOC_1907.id.into(),
                id: s.id.into(),
                chain: Chain::Ethereum,
                listed: s.address.into(),
                class: s.class.into(),
                entity: (!s.entity.is_empty()).then(|| s.entity.to_string()),
                asset: (!s.asset.is_empty()).then(|| s.asset.to_string()),
                said: s.words.into(),
                documented: s
                    .period
                    .map(|(a, b)| format!("deposits between {a} and {b} (UTC dates)")),
            });
        }

        let http = ct_providers::default_http_client().map_err(|e| e.to_string())?;
        let k = key.clone();
        let reader = ct_providers::evm_provider(
            Chain::Ethereum,
            http.clone(),
            std::sync::Arc::new(move || Some(k.clone())),
        )
        .expect("Ethereum");
        let sources_owned: Vec<Box<dyn FactSource>> = vec![
            Box::new(
                ct_verify::account::eth::EthRpc::infura(infura, http.clone())
                    .with_names(std::sync::Arc::new(http.clone())),
            ),
            Box::new(ct_verify::account::eth::EthRpc::publicnode(http)),
        ];
        let sources: Vec<&dyn FactSource> = sources_owned.iter().map(|s| s.as_ref()).collect();
        let tip = retry(|| reader.tip_height()).await? - 64;

        let mut cases = Vec::new();
        let mut excluded = Vec::new();
        for p in &population {
            let pkey = p.key();
            if p.class != "account" {
                excluded.push(Exclusion {
                    key: pkey,
                    reason: if p.class == "connected" {
                        CONNECTED.into()
                    } else {
                        format!("class {}: not an exchange account", p.class)
                    },
                });
                continue;
            }
            eprintln!("{pkey}");
            match self
                .court_account_case(&key, &reader, &sources, tip, p)
                .await?
            {
                Ok(c) => {
                    eprintln!("  {}", c.recorded);
                    cases.push(c);
                }
                Err(reason) => {
                    eprintln!("  left out: {reason}");
                    excluded.push(Exclusion { key: pkey, reason });
                }
            }
        }
        let corpus = CourtAccountCorpus {
            read: today(),
            documents,
            population,
            cases,
            excluded,
        };
        let sha = write_gz(corpus::COURT_ACCOUNTS, &corpus);
        eprintln!(
            "court-accounts: {} addresses, {} cases; {} {sha}",
            corpus.population.len(),
            corpus.cases.len(),
            corpus::COURT_ACCOUNTS
        );
        Ok(())
    }

    /// One account's case, or why it is left out (`Err` of the outer result: the run stops).
    async fn court_account_case(
        &self,
        key: &str,
        reader: &dyn AccountProvider,
        sources: &[&dyn FactSource],
        tip: u64,
        p: &AccountProperty,
    ) -> Result<Result<AccountCourtCase, String>, String> {
        let d = p.listed.to_lowercase();
        let dp = SAID_2020.iter().find(|s| {
            s.doc == p.doc
                && p.id
                    .strip_prefix("DP")
                    .and_then(|n| n.parse::<u32>().ok())
                    .is_some_and(|n| (s.first..=s.last).contains(&n))
        });
        let period = SAID_1907
            .iter()
            .find(|s| p.doc == DOC_1907.id && s.address == d)
            .and_then(|s| s.period);
        // The asset: as the document names it, among those D received.
        let received = self.assets_received(key, &d, tip).await?;
        if received.is_empty() {
            return Ok(Err("never received anything (ether or a token)".into()));
        }
        let contract: Option<String> = match p.asset.as_deref() {
            None => received[0].contract.clone(),
            Some("ETH") => None,
            Some(sym) => {
                let mut found: BTreeSet<String> = BTreeSet::new();
                for m in &received {
                    if m.symbol.eq_ignore_ascii_case(sym)
                        && let Some(c) = &m.contract
                    {
                        found.insert(c.clone());
                    }
                }
                // Beyond the first 1,000 receipts, the token can still be found by symbol
                // through the documented transfer's own period; only one contract may match.
                // A busy address received other tokens first: look in the documented
                // transfer's own days.
                if found.is_empty()
                    && let Some((_, date, _)) = dp.and_then(|s| s.documented)
                    && !date.is_empty()
                {
                    let start = day_start(date);
                    let from_b = self.block_at(key, start, tip).await?;
                    let to_b = self.block_at(key, start + 2 * 86_400, tip).await?;
                    for m in self
                        .transfers_to(key, &d, Some(""), from_b, to_b, false, RECEIPTS_READ)
                        .await?
                    {
                        if m.symbol.eq_ignore_ascii_case(sym)
                            && let Some(c) = &m.contract
                        {
                            found.insert(c.clone());
                        }
                    }
                }
                match found.len() {
                    1 => found.into_iter().next(),
                    0 => {
                        return Ok(Err(format!(
                            "no {sym} among the first {} transfers it received (nor on the \
                             documented transfer's days)",
                            received.len()
                        )));
                    }
                    _ => {
                        return Ok(Err(format!(
                            "{} token contracts named {sym} paid it: {found:?}",
                            found.len()
                        )));
                    }
                }
            }
        };
        // R: the documented transfer, else the oldest receipt in the period, else the oldest.
        let mut chosen_by = String::new();
        let mut receipt: Option<Moved> = None;
        if let Some(s) = dp
            && let Some((amount, date, _)) = s.documented
        {
            let (from_b, to_b) = if date.is_empty() {
                (0, tip)
            } else {
                let start = day_start(date);
                (
                    self.block_at(key, start, tip).await?,
                    self.block_at(key, start + 2 * 86_400, tip).await?,
                )
            };
            let all = self
                .transfers_to(
                    key,
                    &d,
                    contract.as_deref(),
                    from_b,
                    to_b,
                    false,
                    RECEIPTS_READ,
                )
                .await?;
            let hits: Vec<&Moved> = all
                .iter()
                .filter(|m| m.from != d && amount_matches(m.raw, m.decimals, amount))
                .collect();
            match hits.len() {
                1 => {
                    receipt = Some(hits[0].clone());
                    chosen_by = format!(
                        "the documented transfer: the only receipt of {amount} {}{}",
                        p.asset.clone().unwrap_or_default(),
                        if date.is_empty() {
                            String::new()
                        } else {
                            format!(" on {date} or the next day (UTC)")
                        }
                    );
                }
                n => {
                    chosen_by = format!(
                        "{n} receipts match the documented transfer ({amount} {}{}), so by the \
                         fixed rule: ",
                        p.asset.clone().unwrap_or_default(),
                        if date.is_empty() {
                            String::new()
                        } else {
                            format!(" on {date} or the next day")
                        }
                    );
                }
            }
        }
        if receipt.is_none() {
            let (from_b, to_b, what) = match period {
                Some((a, b)) => (
                    self.block_at(key, day_start(a), tip).await?,
                    self.block_at(key, day_start(b) + 86_400, tip).await?,
                    format!("the oldest receipt in the period the document gives ({a} to {b})"),
                ),
                None => (0, tip, "the oldest receipt".to_string()),
            };
            let first = self
                .transfers_to(key, &d, contract.as_deref(), from_b, to_b, false, 20)
                .await?;
            match first.into_iter().find(|m| m.from != d) {
                Some(m) => {
                    chosen_by.push_str(&format!(
                        "{what} of {}",
                        if contract.is_some() {
                            &m.symbol
                        } else {
                            "ether"
                        }
                    ));
                    receipt = Some(m);
                }
                None => return Ok(Err(format!("no receipt: {what}"))),
            }
        }
        let r = receipt.expect("chosen");
        // The seed: the last transfer of the asset into X in a block before R's.
        let x = r.from.clone();
        if x == "0x0000000000000000000000000000000000000000" {
            return Ok(Err(format!(
                "R {} is a mint (from the zero address)",
                r.hash
            )));
        }
        let before = self
            .transfers_to(key, &x, contract.as_deref(), 0, r.block - 1, true, 1)
            .await?;
        let Some(t) = before.into_iter().next() else {
            return Ok(Err(format!(
                "R's sender {x} received none of the asset in a block before R ({})",
                r.hash
            )));
        };
        let parse = |a: &str| Address::parse(Chain::Ethereum, a).map_err(|e| e.to_string());
        let seed = AccountSeed {
            tx_hash: t.hash.clone(),
            to: parse(&x)?,
            token: contract.as_deref().map(parse).transpose()?,
        };
        let config = AccountTraceConfig {
            max_hops: COURT_ACCOUNT_MAX_HOPS,
            as_of_height: Some(tip),
            ..AccountTraceConfig::default()
        };
        let up_to = UpTo::new(reader, tip);
        let rec = AccountRecorder::new(&up_to);
        let report =
            match trace_account(&rec, &NoLabels, seed.clone(), config.clone(), &mut |_| {}).await {
                Ok(r) => r,
                Err(e) => return Ok(Err(format!("the trace failed: {e}"))),
            };
        let mut recording = rec.into_recording();
        recording.tip_height = Some(tip);
        recording.history_source = Some(up_to.history_source());
        recording.tx_source = Some(up_to.name().to_string());
        // The replay from the recording alone must give the same report.
        let replay = AccountReplay::new(recording.clone());
        let again = trace_account(
            &replay,
            &NoLabels,
            seed.clone(),
            config.clone(),
            &mut |_| {},
        )
        .await
        .map_err(|e| format!("{}: the replay failed: {e}", p.key()))?;
        if serde_json::to_value(&again).ok() != serde_json::to_value(&report).ok() {
            return Err(format!(
                "{}: the replay differs from the live trace (an engine bug)",
                p.key()
            ));
        }
        let mut all: BTreeSet<&str> = recording.txs.keys().map(|k| k.as_str()).collect();
        for page in recording.history.values() {
            all.extend(page.transfers.iter().map(|t| t.tx_hash.as_str()));
            all.extend(page.fees.iter().map(|f| f.tx_hash.as_str()));
        }
        let whole = all.len() <= MAX_TO_CHECK;
        // What the decision at D rests on: the seed and R, D's histories, and every address's
        // facts (D's destination's contract check and counts among them). Checked always; the
        // rest (the start's history, which decides only how much reaches D) when small.
        let checked = if whole {
            recording.clone()
        } else {
            let mut sub = recording.clone();
            sub.txs.retain(|h, _| h == &r.hash || h == &t.hash);
            sub.history.retain(|k, _| {
                k.split('|')
                    .next()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&d))
            });
            sub.balances.clear();
            sub
        };
        eprintln!(
            "  checking {} transactions{}",
            if whole {
                all.len()
            } else {
                checked.txs.len()
                    + checked
                        .history
                        .values()
                        .map(|p| p.transfers.len())
                        .sum::<usize>()
            },
            if whole { "" } else { " (the decision's facts)" }
        );
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let v =
            ct_verify::account::verify_account_recording(&checked, sources, now, &mut |_| {}).await;
        let wrong: Vec<String> = v
            .findings
            .iter()
            .filter(|f| f.severity == ct_verify::Severity::Mismatch)
            .map(|f| format!("{}: {}", f.subject, f.detail))
            .collect();
        if !wrong.is_empty() {
            return Ok(Err(format!(
                "a second source contradicts the reader: {}",
                wrong.join("; ")
            )));
        }
        let mut notes: Vec<String> = v
            .findings
            .iter()
            .map(|f| format!("{:?} {}: {}", f.severity, f.subject, f.detail))
            .chain(v.gaps.iter().map(|g| format!("gap: {g}")))
            .collect();
        if !whole {
            notes.insert(
                0,
                format!(
                    "checked: the decision's facts (the seed, R, D's history, every address's \
                     facts); not checked: the other {} transactions the trace read (the \
                     start's history, which decides only how much reaches D), over the {} the \
                     check may read",
                    all.len() - checked.txs.len(),
                    MAX_TO_CHECK
                ),
            );
        }
        Ok(Ok(AccountCourtCase {
            key: p.key(),
            chain: Chain::Ethereum,
            address: d.clone(),
            receipt: r.hash.clone(),
            chosen_by,
            sender: x,
            seed,
            config,
            recorded: at_account(&report, &d).describe(),
            recording,
            checked_by: v.sources.clone(),
            notes,
        }))
    }
}

/// The document's text, by `pdftotext -layout`.
fn pdf_text(pdf: &[u8]) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("ct-error-rates-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("doc.pdf");
    std::fs::write(&path, pdf).map_err(|e| e.to_string())?;
    let out = std::process::Command::new("pdftotext")
        .arg("-layout")
        .arg(&path)
        .arg("-")
        .output()
        .map_err(|e| format!("pdftotext: {e}"))?;
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

/// Every `0x` + 40 hex digits in a text, lower case.
fn regex_addresses(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i + 42 <= b.len() {
        if (b[i] == b'0') && (b[i + 1] == b'x' || b[i + 1] == b'X') {
            let hex = &b[i + 2..i + 42];
            let after = b.get(i + 42).copied().unwrap_or(b' ');
            let before = if i == 0 { b' ' } else { b[i - 1] };
            if hex.iter().all(|c| c.is_ascii_hexdigit())
                && !after.is_ascii_hexdigit()
                && !before.is_ascii_alphanumeric()
            {
                out.insert(String::from_utf8_lossy(&b[i..i + 42]).to_lowercase());
                i += 42;
                continue;
            }
        }
        i += 1;
    }
    out
}
