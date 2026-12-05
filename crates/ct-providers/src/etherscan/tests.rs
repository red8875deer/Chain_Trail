use std::collections::BTreeMap;
use std::sync::Mutex;

use super::*;
use crate::Blockscout;
use crate::fixtures::Fixtures;

/// The small 2021-2024 account of the Blockscout tests: native in and out, a failed swap,
/// EIP-1559 transactions, two internal receipts (one in someone else's transaction).
const EOA: &str = "0x5e903981f9c8fce6c2c48214e3c8056de91c291b";
const SWAP: &str = "0x887547b537acbd6406323ee35d9ce953e9c3d8825713d5f8f491a82d85414bbf";
const FAILED: &str = "0x98b742ee9d";
const USDC_HOLDER: &str = "0x0a847fbabc933a5aeb85f4debb38757a28b3fdf0";
const USDC: &str = "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48";
const USDT: &str = "0xdac17f958d2ee523a2206206994597c13d831ec7";
/// A counterparty in the Exchange 10 golden case whose USDT history eth.blockscout.com
/// lacks four transfers of (no logs at all for their transactions; DATA_SOURCES.md).
const DC58: &str = "0xdc58acf135dd118449e638412c7618253debf324";
const BLOCKSCOUT_LACKS: [&str; 4] = [
    "0xc279e85196e741ca34032ce4f23473def7d3ddec3b30f24ca0b055a418337668",
    "0x06dede7eac60a0a12fd90b958dc9d810821e3cfe8ebe9019f59994188eb31793",
    "0x71f33035f2b6044d45858ab830622799aaf40d39befc2343627b65324b091a5e",
    "0x4f8654531266d710ccf870b05b38b17205cd7a9b8c9ff53da87c7e50a429d1f4",
];

fn eth(a: &str) -> Address {
    Address::parse(Chain::Ethereum, a).unwrap()
}

/// The key for recording (`CT_ETHERSCAN_KEY`), else a stand-in: fixtures hold `<key>`.
fn test_key() -> String {
    std::env::var("CT_ETHERSCAN_KEY")
        .ok()
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "TESTKEY".into())
}

fn key_source(key: Option<String>) -> KeySource {
    Arc::new(move || key.clone())
}

fn api(set: &str) -> Etherscan {
    let key = test_key();
    let f = Arc::new(Fixtures::new("etherscan", set).with_secret(key.clone()));
    Etherscan::with_transport(
        "api.etherscan.io",
        "https://api.etherscan.io/v2/api",
        key_source(Some(key)),
        f,
    )
}

fn blockscout(set: &str) -> Blockscout {
    Blockscout::with_transport(
        "eth.blockscout.com",
        "https://eth.blockscout.com",
        Arc::new(Fixtures::new("blockscout", set)),
    )
}

async fn all_pages(
    p: &dyn AccountProvider,
    address: &Address,
    token: Option<&Address>,
) -> Vec<HistoryPage> {
    let mut pages = Vec::new();
    let mut cursor = None;
    loop {
        let page = p.history(address, token, cursor.as_deref()).await.unwrap();
        cursor = page.next.clone();
        pages.push(page);
        if cursor.is_none() {
            return pages;
        }
    }
}

fn joined(pages: Vec<HistoryPage>) -> HistoryPage {
    let mut all = HistoryPage::default();
    for p in pages {
        all.transfers.extend(p.transfers);
        all.fees.extend(p.fees);
    }
    all
}

/// What moved, independent of how a source numbers transfers within a transaction.
fn moves(page: &HistoryPage, upto: u64) -> Vec<(String, u64, String, String, String, u128)> {
    let mut v: Vec<_> = page
        .transfers
        .iter()
        .filter(|t| t.block_height <= upto)
        .map(|t| {
            (
                t.tx_hash.clone(),
                t.block_height,
                format!("{:?}", t.kind),
                t.from.to_string(),
                t.to.to_string(),
                t.amount.raw,
            )
        })
        .collect();
    v.sort();
    v
}

fn fees(page: &HistoryPage, upto: u64) -> Vec<(String, u64, u32, u128)> {
    let mut v: Vec<_> = page
        .fees
        .iter()
        .filter(|f| f.block_height <= upto)
        .map(|f| (f.tx_hash.clone(), f.block_height, f.tx_index, f.amount))
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn native_history_matches_the_explorer_and_blockscout() {
    let es = api("native_history");
    let me = eth(EOA);
    let page = joined(all_pages(&es, &me, None).await);
    let positions: Vec<_> = page.transfers.iter().map(Transfer::position).collect();
    assert!(positions.windows(2).all(|w| w[0] <= w[1]), "{positions:?}");

    // First movement: 0.01321021 ETH received in block 11934581, position 57.
    let first = &page.transfers[0];
    assert_eq!(
        (first.block_height, first.tx_index, first.time),
        (11_934_581, 57, 1_614_365_555)
    );
    assert_eq!(first.amount.raw, 13_210_210_000_000_000);
    assert_eq!(first.to, me);

    let internal: Vec<_> = page
        .transfers
        .iter()
        .filter(|t| t.kind == TransferKind::Internal)
        .collect();
    assert_eq!(internal.len(), 2);
    // Someone else's transaction: its position comes from the node.
    assert_eq!(
        (internal[0].block_height, internal[0].tx_index),
        (13_626_814, 148)
    );
    assert_eq!(internal[0].amount.raw, 429_193_265_594_377);
    // The ETH back from its own 1inch swap: position from its own txlist row.
    assert_eq!(internal[1].tx_hash, SWAP);
    assert_eq!(internal[1].tx_index, 215);

    // A fee for every transaction it sent, the failed one too, which moves nothing.
    let failed = page
        .fees
        .iter()
        .find(|f| f.tx_hash.starts_with(FAILED))
        .unwrap();
    assert_eq!(failed.amount, 23_707 * 38_500_000_000);
    assert!(!page.transfers.iter().any(|t| t.tx_hash.starts_with(FAILED)));
    let swap_fee = page.fees.iter().find(|f| f.tx_hash == SWAP).unwrap();
    assert_eq!(swap_fee.amount, 170_087 * 12_037_855_994);

    // The same history, movement for movement and fee for fee, as Blockscout's (recorded
    // in Nov 2026, so compared up to its last block).
    let bs = joined(all_pages(&blockscout("native_history"), &me, None).await);
    let upto = bs
        .transfers
        .iter()
        .map(|t| t.block_height)
        .chain(bs.fees.iter().map(|f| f.block_height))
        .max()
        .unwrap();
    assert_eq!(moves(&page, upto), moves(&bs, upto));
    // Fee for fee too, except where Blockscout's gas used is wrong: there the fee is the
    // node's receipt (gasUsed × effectiveGasPrice through Etherscan's proxy, 2026-12-05).
    let ours = fees(&page, upto);
    assert_eq!(ours.len(), 26);
    let theirs: BTreeMap<String, u128> = fees(&bs, upto)
        .into_iter()
        .map(|(h, _, _, a)| (h, a))
        .collect();
    assert_eq!(theirs.len(), 26);
    let differ: Vec<(&str, u128)> = ours
        .iter()
        .filter(|(h, _, _, a)| theirs.get(h) != Some(a))
        .map(|(h, _, _, a)| (h.as_str(), *a))
        .collect();
    assert_eq!(differ, BLOCKSCOUT_FEES_WRONG.to_vec());
}

/// Fees of `EOA`'s transactions that eth.blockscout.com gets wrong (its gas used differs
/// from the receipt's: 30,174 against 51,854 for the first), with the receipt's fee.
const BLOCKSCOUT_FEES_WRONG: [(&str, u128); 8] = [
    (
        "0x390b1a424cf27deb17dfc4bd0184a86d2b34589c6568b6252b858d36de30b5a8",
        12_833_865_000_000_000,
    ),
    (
        "0x491167a794ac9af92c6793a8a735d7de7c5c26a6cf4cdb99dd7efe1464398ef3",
        59_592_611_100_000_000,
    ),
    (
        "0x5a1d7d3e8aa65970b82f9c769e51e4e3f1549d7bf8d76d42971d941370a5e13b",
        6_673_818_633_700_875,
    ),
    (
        "0x5e8cf4df58ae6aea00f8d8af4493ff561045e32a3acdc2382b9d1ba89b4b8ec0",
        14_504_790_300_000_000,
    ),
    (
        "0x89bc9b70c4be86956d10e24800d3a4b50a2ef396056c05993b17a9c6e0dabbc8",
        6_060_115_600_000_000,
    ),
    (
        "0x9dc4b3a91cbabe4aef4f94c152c8c6a984bc1a566c2f773fde46683bb364bb75",
        9_618_245_516_449_050,
    ),
    (
        "0x9f6a35ce12621a45cdb0468a56f3aa9061f4f5245b1a072fd0c2f57eb5d1a701",
        32_612_595_510_250_206,
    ),
    (
        "0xefc93488c6bf36361b4a33a3b6335ff1798b2ac515a4f159931b2187ceb78230",
        31_373_113_200_000_000,
    ),
];

#[tokio::test]
async fn token_history_has_exact_positions_and_matches_blockscout() {
    let es = api("usdc_history");
    let me = eth(USDC_HOLDER);
    let usdc = eth(USDC);
    let page = joined(all_pages(&es, &me, Some(&usdc)).await);
    assert!(page.fees.is_empty());
    assert!(page.transfers.iter().all(|t| t.kind == TransferKind::Token
        && t.asset.contract.as_ref() == Some(&usdc)
        && t.asset.symbol == "USDC"
        && t.asset.decimals == 6));
    let bs = joined(all_pages(&blockscout("usdc_history"), &me, Some(&usdc)).await);
    let upto = bs.transfers.iter().map(|t| t.block_height).max().unwrap();
    assert_eq!(moves(&page, upto), moves(&bs, upto));
    // Unlike Blockscout's token lists, every transfer has its transaction's real position.
    let t = page
        .transfers
        .iter()
        .find(|t| t.amount.raw == 5_333_000_000)
        .unwrap();
    assert_eq!((t.block_height, t.time), (12_760_982, 1_625_401_313));
    assert!(
        page.transfers.iter().all(|t| t.tx_index > 0),
        "{:?}",
        page.transfers
    );
}

#[tokio::test]
async fn the_transfers_blockscout_lacks_are_listed() {
    let es = api("usdt_dc58");
    let page = joined(all_pages(&es, &eth(DC58), Some(&eth(USDT))).await);
    for h in BLOCKSCOUT_LACKS {
        assert!(page.transfers.iter().any(|t| t.tx_hash == h), "{h} missing");
    }
    // 182.649539 USDT out to 0x689c… in block 10081906 (the node's receipt has it).
    let t = page
        .transfers
        .iter()
        .find(|t| t.tx_hash == BLOCKSCOUT_LACKS[1])
        .unwrap();
    assert_eq!((t.block_height, t.amount.raw), (10_081_906, 182_649_539));
    assert_eq!(t.from, eth(DC58));
    assert_eq!(t.to, eth("0x689c56aef474df92d44a1b70850f808488f9769c"));
}

#[tokio::test]
async fn no_key_means_no_histories_and_nothing_is_requested() {
    let f = Arc::new(Fixtures::new("etherscan", "none"));
    let es =
        Etherscan::with_transport("api.etherscan.io", "https://x", key_source(None), f.clone());
    let e = es.history(&eth(EOA), None, None).await.unwrap_err();
    assert!(matches!(e, ProviderError::Unsupported(_)), "{e}");
    assert_eq!(f.requested(""), 0);
}

// --- Paging, on a scripted Etherscan -------------------------------------------------------

/// Answers `tokentx` from a list of (block, value) rows the way Etherscan does: rows from
/// `startblock` to `endblock`, `page`/`offset`, at most `cap` rows per answer.
struct Scripted {
    rows: Vec<(u64, u64)>,
    cap: usize,
    calls: Mutex<Vec<String>>,
}

impl Scripted {
    fn param(url: &str, name: &str) -> u64 {
        url.split(['?', '&'])
            .find_map(|p| p.strip_prefix(&format!("{name}=")))
            .unwrap()
            .parse()
            .unwrap()
    }
}

#[async_trait]
impl Transport for Scripted {
    async fn get_text(&self, _: &str, url: &str) -> Result<String> {
        self.calls.lock().unwrap().push(url.to_string());
        assert!(url.contains("apikey=SECRET"));
        let (start, end) = (Self::param(url, "startblock"), Self::param(url, "endblock"));
        let (page, offset) = (
            Self::param(url, "page") as usize,
            Self::param(url, "offset") as usize,
        );
        let rows: Vec<Value> = self
            .rows
            .iter()
            .filter(|(b, _)| (start..=end).contains(b))
            .enumerate()
            .skip((page - 1) * offset)
            .take(offset.min(self.cap))
            .map(|(i, (b, v))| {
                serde_json::json!({
                    "blockNumber": b.to_string(),
                    "timeStamp": (1_600_000_000 + b).to_string(),
                    "hash": format!("0x{:064x}", b * 10_000 + i as u64),
                    "from": "0x00000000000000000000000000000000000000b2",
                    "to": "0x00000000000000000000000000000000000000a1",
                    "contractAddress": USDT,
                    "value": v.to_string(),
                    "tokenSymbol": "USDT",
                    "tokenDecimal": "6",
                    "transactionIndex": "3",
                })
            })
            .collect();
        let answer = if rows.is_empty() {
            serde_json::json!({"status": "0", "message": "No transactions found", "result": []})
        } else {
            serde_json::json!({"status": "1", "message": "OK", "result": rows})
        };
        Ok(answer.to_string())
    }
}

fn scripted(rows: Vec<(u64, u64)>, cap: usize) -> (Etherscan, Arc<Scripted>) {
    let s = Arc::new(Scripted {
        rows,
        cap,
        calls: Mutex::new(Vec::new()),
    });
    let es = Etherscan::with_transport(
        "api.etherscan.io",
        "https://api.etherscan.io/v2/api",
        key_source(Some("SECRET".into())),
        s.clone(),
    );
    (es, s)
}

const A1: &str = "0x00000000000000000000000000000000000000a1";

#[tokio::test]
async fn long_histories_are_read_whole_in_pages_that_end_at_block_boundaries() {
    // 2,500 transfers, 7 per block: every 1,000-row answer ends mid-block.
    let rows: Vec<(u64, u64)> = (0..2_500u64).map(|i| (100 + i / 7, i + 1)).collect();
    let (es, s) = scripted(rows.clone(), LIST_ROWS);
    let pages = all_pages(&es, &eth(A1), Some(&eth(USDT))).await;
    assert_eq!(pages.len(), 3);
    let all = joined(pages.clone());
    let mut got: Vec<u128> = all.transfers.iter().map(|t| t.amount.raw).collect();
    got.sort();
    let want: Vec<u128> = rows.iter().map(|(_, v)| *v as u128).collect();
    assert_eq!(got, want, "every transfer once");
    for w in pages.windows(2) {
        let last = w[0].transfers.last().unwrap().block_height;
        let first = w[1].transfers.first().unwrap().block_height;
        assert!(first > last, "a block split across pages");
    }
    // The last, shorter answer was confirmed to be the end.
    assert!(
        s.calls
            .lock()
            .unwrap()
            .iter()
            .any(|u| u.contains("offset=1&"))
    );
}

#[tokio::test]
async fn a_silently_cut_answer_is_an_error_never_a_short_history() {
    let rows: Vec<(u64, u64)> = (0..900u64).map(|i| (100 + i, i + 1)).collect();
    let (es, _) = scripted(rows, 400);
    let e = es
        .history(&eth(A1), Some(&eth(USDT)), None)
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::BadResponse { .. }), "{e}");
    assert!(e.to_string().contains("there are more"), "{e}");
    assert!(!e.to_string().contains("SECRET"));
}

#[tokio::test]
async fn a_block_with_more_rows_than_one_answer_cannot_be_listed() {
    let rows: Vec<(u64, u64)> = (0..1_200u64).map(|i| (500, i + 1)).collect();
    let (es, _) = scripted(rows, LIST_ROWS);
    let e = es
        .history(&eth(A1), Some(&eth(USDT)), None)
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::Unavailable { .. }), "{e}");
}

#[tokio::test]
async fn spam_runs_cannot_hold_the_cursor_in_place() {
    // 1,500 zero-value transfers, then one real one: the pages move past the spam.
    let mut rows: Vec<(u64, u64)> = (0..1_500u64).map(|i| (100 + i / 3, 0)).collect();
    rows.push((900, 5));
    let (es, _) = scripted(rows, LIST_ROWS);
    let all = joined(all_pages(&es, &eth(A1), Some(&eth(USDT))).await);
    assert_eq!(all.transfers.len(), 1);
    assert_eq!(all.transfers[0].block_height, 900);
}

// --- Which source reads a history ------------------------------------------------------------

/// Stands in for Blockscout: answers histories with an empty page tagged as its own.
struct Rest;

#[async_trait]
impl AccountProvider for Rest {
    fn name(&self) -> &str {
        "eth.blockscout.com"
    }
    fn chain(&self) -> Chain {
        Chain::Ethereum
    }
    async fn tip_height(&self) -> Result<u64> {
        Ok(1)
    }
    async fn account(&self, a: &Address) -> Result<AccountSummary> {
        Err(ProviderError::NotFound(a.to_string()))
    }
    async fn history(
        &self,
        _: &Address,
        _: Option<&Address>,
        c: Option<&str>,
    ) -> Result<HistoryPage> {
        assert!(c.is_none_or(|c| c.starts_with("bs1:")));
        Ok(HistoryPage::default())
    }
    async fn tx(&self, h: &str) -> Result<AccountTx> {
        Err(ProviderError::NotFound(h.into()))
    }
    async fn recent(&self, _: &Address, _: Option<&str>) -> Result<HistoryPage> {
        Ok(HistoryPage::default())
    }
}

#[tokio::test]
async fn histories_come_from_etherscan_only_while_a_key_is_saved() {
    let key: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let k = key.clone();
    let source: KeySource = Arc::new(move || k.lock().unwrap().clone());
    let s = Arc::new(Scripted {
        rows: vec![(100, 7)],
        cap: LIST_ROWS,
        calls: Mutex::new(Vec::new()),
    });
    let es = Etherscan::with_transport("api.etherscan.io", "https://x", source, s.clone());
    let both = EthereumAccount::new(es, FallbackAccount::new(vec![Box::new(Rest)]));
    let (a, t) = (eth(A1), eth(USDT));

    // No key: Blockscout, and the cache keeps its first pages apart.
    assert_eq!(both.history_source(), "eth.blockscout.com");
    assert_eq!(both.name(), "eth.blockscout.com");
    assert!(
        both.history(&a, Some(&t), None)
            .await
            .unwrap()
            .transfers
            .is_empty()
    );
    assert!(s.calls.lock().unwrap().is_empty());

    // Key saved: Etherscan, at once.
    *key.lock().unwrap() = Some("SECRET".into());
    assert_eq!(both.history_source(), "api.etherscan.io");
    assert_eq!(
        both.name(),
        "api.etherscan.io (histories) and eth.blockscout.com"
    );
    let page = both.history(&a, Some(&t), None).await.unwrap();
    assert_eq!(page.transfers.len(), 1);
    // A history Blockscout started finishes there.
    both.history(&a, Some(&t), Some("bs1:a:5")).await.unwrap();
    // A failing Etherscan is an error, never a silent switch to Blockscout.
    *key.lock().unwrap() = Some("SECRET".into());
    let failing = EthereumAccount::new(
        Etherscan::with_transport(
            "api.etherscan.io",
            "https://x",
            Arc::new(|| Some("SECRET".to_string())),
            Arc::new(Down),
        ),
        FallbackAccount::new(vec![Box::new(Rest)]),
    );
    assert!(failing.history(&a, Some(&t), None).await.is_err());
}

struct Down;

#[async_trait]
impl Transport for Down {
    async fn get_text(&self, s: &str, _: &str) -> Result<String> {
        Err(ProviderError::Unavailable {
            source_name: s.into(),
            detail: "down".into(),
        })
    }
}

/// Live: needs `CT_ETHERSCAN_KEY`.
#[tokio::test]
#[ignore = "live: api.etherscan.io with a real key"]
async fn live_etherscan_history() {
    let key = std::env::var("CT_ETHERSCAN_KEY").expect("CT_ETHERSCAN_KEY");
    let es = Etherscan::mainnet(key_source(Some(key)), crate::default_http_client().unwrap());
    let page = joined(all_pages(&es, &eth(USDC_HOLDER), Some(&eth(USDC))).await);
    assert!(page.transfers.len() >= 9);
    assert!(es.tip_height().await.unwrap() > 20_000_000);
}
