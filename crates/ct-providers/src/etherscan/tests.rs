use std::collections::BTreeMap;
use std::sync::Mutex;

use super::*;
use crate::fixtures::Fixtures;

/// A small 2021-2024 account: native in and out, a failed swap,
/// EIP-1559 transactions, two internal receipts (one in someone else's transaction).
const EOA: &str = "0x5e903981f9c8fce6c2c48214e3c8056de91c291b";
const SWAP: &str = "0x887547b537acbd6406323ee35d9ce953e9c3d8825713d5f8f491a82d85414bbf";
const FAILED: &str = "0x98b742ee9d";
const USDC_HOLDER: &str = "0x0a847fbabc933a5aeb85f4debb38757a28b3fdf0";
const USDC: &str = "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48";
const USDT: &str = "0xdac17f958d2ee523a2206206994597c13d831ec7";
/// A counterparty in the Exchange 10 golden case, and four of its USDT transfers that the
/// former second index lacked (no logs at all for their transactions; ADR-0019).
const DC58: &str = "0xdc58acf135dd118449e638412c7618253debf324";
const DC58_USDT: [&str; 4] = [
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
async fn native_history_has_exact_positions_fees_and_internal_transfers() {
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

    // Up to the swap's block: 14 movements and 26 fees, each fee the receipt's.
    let upto = 20_794_024;
    assert_eq!(moves(&page, upto).len(), 14);
    let ours: BTreeMap<String, u128> = fees(&page, upto)
        .into_iter()
        .map(|(h, _, _, a)| (h, a))
        .collect();
    assert_eq!(ours.len(), 26);
    for (h, fee) in RECEIPT_FEES {
        assert_eq!(ours.get(h), Some(&fee), "{h}");
    }
}

/// Fees of `EOA`'s transactions as their receipts give them (gas used × effective gas price,
/// read through Etherscan's proxy on 2026-12-05). An index that reads gas used wrongly gets
/// these wrong (the former second index had 30,174 against 51,854 for the first; ADR-0019).
const RECEIPT_FEES: [(&str, u128); 8] = [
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
async fn token_history_has_exact_positions() {
    let es = api("usdc_history");
    let me = eth(USDC_HOLDER);
    let usdc = eth(USDC);
    let page = joined(all_pages(&es, &me, Some(&usdc)).await);
    assert!(page.fees.is_empty());
    assert!(page.transfers.iter().all(|t| t.kind == TransferKind::Token
        && t.asset.contract.as_ref() == Some(&usdc)
        && t.asset.symbol == "USDC"
        && t.asset.decimals == 6));
    assert_eq!(moves(&page, 15_022_457).len(), 9);
    // Every transfer has its transaction's real position.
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
async fn the_four_dc58_transfers_are_listed() {
    let es = api("usdt_dc58");
    let page = joined(all_pages(&es, &eth(DC58), Some(&eth(USDT))).await);
    for h in DC58_USDT {
        assert!(page.transfers.iter().any(|t| t.tx_hash == h), "{h} missing");
    }
    // 182.649539 USDT out to 0x689c… in block 10081906 (the node's receipt has it).
    let t = page
        .transfers
        .iter()
        .find(|t| t.tx_hash == DC58_USDT[1])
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
    assert!(matches!(e, ProviderError::KeyRequired(_)), "{e}");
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

// --- Key required ----------------------------------------------------------------------------

#[tokio::test]
async fn every_call_needs_a_key_and_a_saved_key_applies_at_once() {
    let key: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let k = key.clone();
    let source: KeySource = Arc::new(move || k.lock().unwrap().clone());
    let s = Arc::new(Scripted {
        rows: vec![(100, 7)],
        cap: LIST_ROWS,
        calls: Mutex::new(Vec::new()),
    });
    let es = Etherscan::with_transport("api.etherscan.io", "https://x", source, s.clone());
    let (a, t) = (eth(A1), eth(USDT));
    let needs_key = |e: ProviderError| {
        assert!(
            matches!(&e, ProviderError::KeyRequired(m) if m.contains("Settings")),
            "{e}"
        );
        assert!(!e.should_fall_back());
    };
    needs_key(es.history(&a, Some(&t), None).await.unwrap_err());
    needs_key(es.tx(&format!("0x{}", "ab".repeat(32))).await.unwrap_err());
    needs_key(es.account(&a).await.unwrap_err());
    needs_key(es.recent(&a, None).await.unwrap_err());
    needs_key(es.token_balances(&a).await.unwrap_err());
    needs_key(es.tip_height().await.unwrap_err());
    assert!(s.calls.lock().unwrap().is_empty());
    assert_eq!(es.history_source(), "api.etherscan.io");

    // Key saved: answered at once.
    *key.lock().unwrap() = Some("SECRET".into());
    let page = es.history(&a, Some(&t), None).await.unwrap();
    assert_eq!(page.transfers.len(), 1);
    // A failing Etherscan is an error: there is no other source to switch to.
    let failing = Etherscan::with_transport(
        "api.etherscan.io",
        "https://x",
        Arc::new(|| Some("SECRET".to_string())),
        Arc::new(Down),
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

// --- Transactions, address facts, balances, recent activity (saved real answers) ---------------

/// Uniswap V2 Router 02 (a busy, verified contract).
const ROUTER: &str = "0x7a250d5630b4cf539739df2c5dacb4c659f2488d";
const FAILED_TX: &str = "0x98b742ee9dc2b2842e31d0782a2a0c336009ba245219dae6372d4e28ef9d8d89";
/// The first ether transfer between two people (block 46,147, 2015): before Byzantium, so
/// its receipt has no status.
const FIRST_TRANSFER: &str = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";

type Moved = (String, String, u128, TransferKind, Option<String>);

fn tx_moves(tx: &AccountTx) -> Vec<Moved> {
    let mut v: Vec<Moved> = tx
        .transfers
        .iter()
        .map(|t| {
            (
                t.from.to_string(),
                t.to.to_string(),
                t.amount.raw,
                t.kind,
                t.asset.contract.as_ref().map(|c| c.to_string()),
            )
        })
        .collect();
    v.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    v
}

#[tokio::test]
async fn swap_transaction_from_the_node() {
    let es = api("tx_swap");
    let tx = es.tx(SWAP).await.unwrap();
    let me = eth(EOA);
    assert!(tx.success);
    assert_eq!(tx.from, me);
    assert_eq!(tx.tx_index, 215);
    let block = tx.block.as_ref().unwrap();
    assert_eq!(
        (block.height, block.time),
        (20_794_024, 1_726_862_123) // 2024-09-20 19:55:23 UTC
    );
    assert_eq!(
        block.hash,
        "0x5e0cf4168bb770c3ee9190737d51f53819123af46e0271b4d14a3714ebdb1285"
    );
    // Gas used × the effective gas price of the receipt.
    assert_eq!(tx.fee, 170_087 * 12_037_855_994);
    // The 4-byte selector of 1inch's `swap`.
    assert!(tx.method.as_deref().is_some_and(|m| m.len() == 10));
    // Token symbols as Etherscan's token lists give them (equal to the history's assets).
    let ccv2 = tx
        .transfers
        .iter()
        .find(|t| t.from == me && t.kind == TransferKind::Token)
        .unwrap();
    assert_eq!(
        (ccv2.asset.symbol.as_str(), ccv2.asset.decimals),
        ("CCv2", 18)
    );
    assert_eq!(ccv2.index, 735);
    let back: Vec<_> = tx.transfers.iter().filter(|t| t.to == me).collect();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].kind, TransferKind::Internal);
    assert_eq!(back[0].amount.raw, 10_639_505_428_341_797);

    // 9 movements. The WETH unwrap's `Withdrawal` event (no `Transfer` event) is a move of
    // WETH from the router to the WETH contract, which pays the same amount of ether back to
    // the router (an internal transfer): never a burn to the zero address.
    let moved = tx_moves(&tx);
    assert_eq!(moved.len(), 9);
    let weth = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
    let router = "0xe37e799d5077682fa0a244d46e5649f71457bd09";
    let zero = "0x0000000000000000000000000000000000000000";
    let unwrap: Vec<_> = tx
        .transfers
        .iter()
        .filter(|t| t.to.as_str() == weth)
        .collect();
    assert_eq!(unwrap.len(), 1);
    assert_eq!(
        (
            unwrap[0].from.as_str(),
            unwrap[0].amount.raw,
            unwrap[0].kind
        ),
        (router, 10_639_505_428_341_797, TransferKind::Token)
    );
    assert_eq!(
        (unwrap[0].asset.symbol.as_str(), unwrap[0].asset.decimals),
        ("WETH", 18)
    );
    assert!(tx.transfers.iter().any(|t| t.from.as_str() == weth
        && t.to.as_str() == router
        && t.kind == TransferKind::Internal
        && t.amount.raw == 10_639_505_428_341_797));
    assert!(
        !moved
            .iter()
            .any(|m| m.1 == zero && m.4.as_deref() == Some(weth))
    );
}

#[tokio::test]
async fn failed_transaction_pays_its_fee_and_moves_nothing() {
    let es = api("tx_failed");
    let tx = es.tx(FAILED_TX).await.unwrap();
    assert!(!tx.success);
    assert_eq!(tx.fee, 23_707 * 38_500_000_000);
    assert!(tx.transfers.is_empty());
    assert_eq!(tx.block.unwrap().height, 13_000_033);
}

/// A transaction the former second index had no logs for (block 10,081,906): the node's
/// receipt holds its USDT transfer.
#[tokio::test]
async fn transaction_with_one_usdt_log_in_block_10081906() {
    let es = api("tx_lacking_logs");
    let tx = es.tx(DC58_USDT[1]).await.unwrap();
    assert!(tx.success);
    let usdt: Vec<_> = tx
        .transfers
        .iter()
        .filter(|t| t.asset.contract == Some(eth(USDT)))
        .collect();
    assert_eq!(usdt.len(), 1);
    assert_eq!(usdt[0].block_height, 10_081_906);
    assert_eq!(
        (usdt[0].from.clone(), usdt[0].amount.raw),
        (eth(DC58), 182_649_539)
    );
    assert_eq!(
        (usdt[0].asset.symbol.as_str(), usdt[0].asset.decimals),
        ("USDT", 6)
    );
}

#[tokio::test]
async fn transaction_before_byzantium_takes_its_status_from_etherscan() {
    let es = api("tx_2015");
    let tx = es.tx(FIRST_TRANSFER).await.unwrap();
    assert!(tx.success);
    assert_eq!(tx.block.as_ref().unwrap().height, 46_147);
    assert_eq!(tx.fee, 21_000 * 50_000_000_000_000);
    assert_eq!(tx.transfers.len(), 1);
    assert_eq!(tx.transfers[0].kind, TransferKind::Native);
    assert_eq!(tx.transfers[0].amount.raw, 31_337);
}

#[tokio::test]
async fn unknown_transaction_is_not_found() {
    let es = api("tx_unknown");
    let e = es.tx(&format!("0x{}", "12".repeat(32))).await.unwrap_err();
    assert!(matches!(e, ProviderError::NotFound(_)), "{e}");
}

#[tokio::test]
async fn address_facts_from_code_balance_and_lists() {
    let es = api("accounts");
    let router = es.account(&eth(ROUTER)).await.unwrap();
    assert!(router.is_contract);
    assert_eq!(router.contract_name.as_deref(), Some("UniswapV2Router02"));
    // Millions of transactions: the busy-wallet band's floor, not a guess.
    assert_eq!(router.tx_count, 10_000);
    assert_eq!(router.first_seen, None);
    assert!(router.last_seen.is_some());

    let eoa = es.account(&eth(EOA)).await.unwrap();
    assert!(!eoa.is_contract);
    assert_eq!(eoa.contract_name, None);
    assert_eq!(eoa.tx_count, 34);
    assert!(eoa.token_transfer_count > 0);
    // Its first movement: the ether received in block 11,934,581.
    assert_eq!(eoa.first_seen, Some(1_614_365_555));
}

#[tokio::test]
async fn token_balances_of_the_tokens_moved() {
    let es = api("balances");
    let b = es.token_balances(&eth(EOA)).await.unwrap();
    assert!(b.iter().all(|t| t.amount > 0 && t.asset.contract.is_some()));
    // One `tokenbalance` call per token the account moved, after its token list.
    let index: BTreeMap<String, String> = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/etherscan/balances.index.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(index.keys().any(|u| u.contains("action=tokenbalance")));
}

#[tokio::test]
async fn recent_activity_newest_first_across_assets() {
    let es = api("recent");
    let me = eth(EOA);
    let mut all = Vec::new();
    let mut cursor = None;
    loop {
        let page = es.recent(&me, cursor.as_deref()).await.unwrap();
        assert!(page.fees.is_empty());
        all.extend(page.transfers);
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    let positions: Vec<_> = all.iter().map(|t| (t.block_height, t.tx_index)).collect();
    assert!(positions.windows(2).all(|w| w[0] >= w[1]), "{positions:?}");
    // Native, internal and token movements.
    assert!(all.iter().any(|t| t.kind == TransferKind::Token));
    assert!(all.iter().any(|t| t.kind == TransferKind::Internal));
    assert!(all.iter().any(|t| t.kind == TransferKind::Native));
    assert!(all.iter().all(|t| t.from == me || t.to == me));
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

/// A small 2023-2024 account that wrapped ether twice, unwrapped three times and received
/// WETH twice (from 0xf0f068…, blocks 18,986,861 and 18,986,864).
const WRAPPER: &str = "0x6462149ea1322246a0a0d92cadcea01b36fb30f9";
/// Its first wrap: 0.26 ether in, 0.26 WETH back (block 18,616,873).
const WRAP: &str = "0xdc74af29f65fa1f39a760b480cfbee08a745ef712dbe0d582303245fd2bcf3c0";

#[tokio::test]
async fn weth_history_holds_wraps_and_unwraps() {
    let es = api("weth_history");
    let me = eth(WRAPPER);
    let weth = eth(WETH);
    let page = joined(all_pages(&es, &me, Some(&weth)).await);
    assert!(page.fees.is_empty());
    assert!(page.transfers.iter().all(|t| t.kind == TransferKind::Token
        && t.asset.contract.as_ref() == Some(&weth)
        && (t.asset.symbol.as_str(), t.asset.decimals) == ("WETH", 18)
        && (t.from == me || t.to == me)
        && t.tx_index > 0));
    let upto = 19_000_008;
    let wraps = |from: &Address, to: &Address| {
        page.transfers
            .iter()
            .filter(|t| t.block_height <= upto && &t.from == from && &t.to == to)
            .map(|t| t.amount.raw)
            .collect::<Vec<_>>()
    };
    // Deposits come from the WETH contract, withdrawals go to it (never the zero address).
    assert_eq!(
        wraps(&weth, &me),
        vec![260_000_000_000_000_000, 60_000_000_000_000_000]
    );
    assert_eq!(
        wraps(&me, &weth),
        vec![
            260_000_000_000_000_000,
            113_940_000_000_000_000,
            60_000_000_000_000_000
        ]
    );
    // Numbered as the transaction reader numbers them: by log index.
    let t = page.transfers.iter().find(|t| t.tx_hash == WRAP).unwrap();
    assert_eq!((t.block_height, t.tx_index, t.index), (18_616_873, 49, 105));
    // The balance replay never goes below zero and ends where the moves leave it: every
    // unwrap is covered by a wrap or a receipt (without the wraps it would not be).
    let mut balance: i128 = 0;
    for t in page.transfers.iter().filter(|t| t.block_height <= upto) {
        balance += if t.to == me { 1 } else { -1 } * t.amount.raw as i128;
        assert!(balance >= 0, "below zero at {}", t.tx_hash);
    }
    assert_eq!(balance, 0);
}

#[tokio::test]
async fn wrap_transaction_moves_weth_from_the_contract() {
    let es = api("tx_wrap");
    let tx = es.tx(WRAP).await.unwrap();
    let me = eth(WRAPPER);
    let weth = eth(WETH);
    let native: Vec<_> = tx
        .transfers
        .iter()
        .filter(|t| t.kind == TransferKind::Native)
        .collect();
    assert_eq!(native.len(), 1);
    assert_eq!(
        (&native[0].from, &native[0].to, native[0].amount.raw),
        (&me, &weth, 260_000_000_000_000_000)
    );
    let wrapped: Vec<_> = tx
        .transfers
        .iter()
        .filter(|t| t.kind == TransferKind::Token)
        .collect();
    assert_eq!(wrapped.len(), 1);
    let w = wrapped[0];
    assert_eq!(
        (&w.from, &w.to, w.amount.raw, w.index),
        (&weth, &me, 260_000_000_000_000_000, 105)
    );
    assert_eq!((w.asset.symbol.as_str(), w.asset.decimals), ("WETH", 18));
}

/// The WETH contract: Etherscan answered 999 rows (34 repeated) when asked for 1,000 of its
/// token transfers, newest first (2026-12-07). A short answer that is not the end is counted
/// from the band's rows alone, never from the answer's length.
#[tokio::test]
async fn a_short_answer_that_is_not_the_end_counts_by_the_band() {
    let es = api("weth_contract");
    let s = es.account(&eth(WETH)).await.unwrap();
    assert!(s.is_contract);
    assert_eq!(s.contract_name.as_deref(), Some("WETH9"));
    assert_eq!((s.tx_count, s.token_transfer_count), (10_000, 10_000));
}
