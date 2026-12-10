use std::collections::BTreeMap;

use super::*;
use ct_core::{
    BridgeDeposit, BridgeProtocol, ChainNumbering, DepositFee, SwapAsk, ToChain, WormholeMessage,
    WormholeOrigin, WormholePayload,
};

use crate::evm::WETH;
use crate::fixtures::Fixtures;

/// A small 2021-2024 account: native in and out, a failed swap,
/// EIP-1559 transactions, two internal receipts (one in someone else's transaction).
const EOA: &str = "0x5e903981f9c8fce6c2c48214e3c8056de91c291b";
const SWAP: &str = "0x887547b537acbd6406323ee35d9ce953e9c3d8825713d5f8f491a82d85414bbf";
const FAILED: &str = "0x98b742ee9d";
const FAILED_TX: &str = "0x98b742ee9dc2b2842e31d0782a2a0c336009ba245219dae6372d4e28ef9d8d89";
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
/// The first ether transfer between two people (block 46,147, 2015): before Byzantium, so
/// its receipt has no status.
const FIRST_TRANSFER: &str = "0x5c504ed432cb51138bcf09aa5e8a410dd4a1e204ef84bfed1be16dfba1b22060";
/// A small 2023-2024 account that wrapped ether twice, unwrapped three times and received
/// WETH twice (from 0xf0f068…, blocks 18,986,861 and 18,986,864).
const WRAPPER: &str = "0x6462149ea1322246a0a0d92cadcea01b36fb30f9";
/// Its first wrap: 0.26 ether in, 0.26 WETH back (block 18,616,873).
const WRAP: &str = "0xdc74af29f65fa1f39a760b480cfbee08a745ef712dbe0d582303245fd2bcf3c0";
/// Fees of `EOA`'s transactions as their receipts give them (gas used × effective gas price,
/// 2026-12-05). An index that reads gas used wrongly gets these wrong (the former second index
/// had 30,174 against 51,854 for the first; ADR-0019).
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

fn eth(a: &str) -> Address {
    Address::parse(Chain::Ethereum, a).unwrap()
}

fn recording() -> bool {
    std::env::var_os("CT_RECORD_FIXTURES").is_some()
}

/// The key for recording (`CT_ALCHEMY_KEY`), else a stand-in: it is sent in a header and
/// never saved in a fixture.
fn test_key() -> String {
    std::env::var("CT_ALCHEMY_KEY")
        .ok()
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "TESTKEY".into())
}

fn key_source(key: Option<String>) -> KeySource {
    Arc::new(move || key.clone())
}

/// The reader on the saved answers of `set` (paced only while recording live answers).
fn api(set: &str) -> Alchemy {
    let f = Arc::new(Fixtures::new("alchemy", set));
    let a = Alchemy::with_transport(ALCHEMY_HOST, ALCHEMY_URL, key_source(Some(test_key())), f);
    if recording() { a } else { a.unpaced() }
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

#[tokio::test]
async fn native_history_has_exact_positions_fees_and_internal_transfers() {
    let al = api("native_history");
    let me = eth(EOA);
    let page = joined(all_pages(&al, &me, None).await);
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
    // Someone else's transaction: its position from its receipt.
    assert_eq!(
        (internal[0].block_height, internal[0].tx_index),
        (13_626_814, 148)
    );
    assert_eq!(internal[0].amount.raw, 429_193_265_594_377);
    // The ETH back from its own 1inch swap.
    assert_eq!(internal[1].tx_hash, SWAP);
    assert_eq!(internal[1].tx_index, 215);

    // A fee for every transaction it sent. The failed one is in no list: the nonce says one
    // is missing, and it is found in its block. It moves nothing.
    let failed = page
        .fees
        .iter()
        .find(|f| f.tx_hash.starts_with(FAILED))
        .unwrap();
    assert_eq!(failed.amount, 23_707 * 38_500_000_000);
    assert_eq!(failed.block_height, 13_000_033);
    assert!(!page.transfers.iter().any(|t| t.tx_hash.starts_with(FAILED)));
    let swap_fee = page.fees.iter().find(|f| f.tx_hash == SWAP).unwrap();
    assert_eq!(swap_fee.amount, 170_087 * 12_037_855_994);

    // Up to the swap's block: 14 movements and 26 fees (as the chain records them), each fee
    // the receipt's.
    let upto = 20_794_024;
    assert_eq!(moves(&page, upto).len(), 14);
    let ours: BTreeMap<String, u128> = page
        .fees
        .iter()
        .filter(|f| f.block_height <= upto)
        .map(|f| (f.tx_hash.clone(), f.amount))
        .collect();
    assert_eq!(ours.len(), 26);
    for (h, fee) in RECEIPT_FEES {
        assert_eq!(ours.get(h), Some(&fee), "{h}");
    }
    // Every fee once.
    assert_eq!(
        page.fees.len(),
        page.fees
            .iter()
            .map(|f| &f.tx_hash)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    );
}

#[tokio::test]
async fn token_history_in_chain_order_by_log_index() {
    let al = api("usdc_history");
    let me = eth(USDC_HOLDER);
    let usdc = eth(USDC);
    let page = joined(all_pages(&al, &me, Some(&usdc)).await);
    assert!(page.fees.is_empty());
    assert!(page.transfers.iter().all(|t| t.kind == TransferKind::Token
        && t.asset.contract.as_ref() == Some(&usdc)
        && t.asset.symbol == "USDC"
        && t.asset.decimals == 6));
    assert_eq!(moves(&page, 15_022_457).len(), 9);
    let t = page
        .transfers
        .iter()
        .find(|t| t.amount.raw == 5_333_000_000)
        .unwrap();
    assert_eq!((t.block_height, t.time), (12_760_982, 1_625_401_313));
    // No position in the block (the list does not say), chain order by log index.
    let order: Vec<_> = page.transfers.iter().map(Transfer::position).collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert!(page.transfers.iter().all(|t| t.tx_index == 0));
}

#[tokio::test]
async fn the_four_dc58_transfers_are_listed() {
    let al = api("usdt_dc58");
    let page = joined(all_pages(&al, &eth(DC58), Some(&eth(USDT))).await);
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
    let f = Arc::new(Fixtures::new("alchemy", "none"));
    let al = Alchemy::with_transport(ALCHEMY_HOST, "https://x", key_source(None), f.clone());
    let e = al.history(&eth(EOA), None, None).await.unwrap_err();
    assert!(matches!(e, ProviderError::KeyRequired(_)), "{e}");
    assert_eq!(f.requested(""), 0);
}

// --- Paging, on a scripted Transfers API ---------------------------------------------------

/// Answers `alchemy_getAssetTransfers` from a list of (block, value) USDT rows the way
/// Alchemy does: rows from `fromBlock` to `toBlock` in `order`, `maxCount` at most `cap` a
/// request, continued by a page key; the tip from `eth_blockNumber`.
struct Scripted {
    rows: Vec<(u64, u64)>,
    cap: usize,
    tip: u64,
    calls: Mutex<Vec<String>>,
}

#[async_trait]
impl Transport for Scripted {
    async fn get_text(&self, _: &str, url: &str) -> Result<String> {
        panic!("GET {url}")
    }

    async fn post_json_text_bearer(
        &self,
        _: &str,
        url: &str,
        body: &str,
        key: &str,
    ) -> Result<String> {
        assert_eq!(key, "SECRET");
        assert!(!url.contains("SECRET") && !body.contains("SECRET"));
        self.calls.lock().unwrap().push(body.to_string());
        let req: Value = serde_json::from_str(body).unwrap();
        let result = match req["method"].as_str().unwrap() {
            "eth_blockNumber" => json!(format!("0x{:x}", self.tip)),
            "alchemy_getAssetTransfers" => {
                let q = &req["params"][0];
                let n = |v: &Value| u64::from_str_radix(&v.as_str().unwrap()[2..], 16).unwrap();
                let (start, end, max) = (n(&q["fromBlock"]), n(&q["toBlock"]), n(&q["maxCount"]));
                let skip: usize = q["pageKey"].as_str().map_or(0, |k| k.parse().unwrap());
                let mut matching: Vec<(usize, &(u64, u64))> = self
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, (b, _))| (start..=end).contains(b))
                    .collect();
                if q["order"] == "desc" {
                    matching.reverse();
                }
                let take = (max as usize).min(self.cap);
                let page: Vec<Value> = matching
                    .iter()
                    .skip(skip)
                    .take(take)
                    .map(|(i, (b, v))| {
                        let hash = format!("0x{:064x}", 1_000_000 + i);
                        json!({
                            "blockNum": format!("0x{b:x}"),
                            "uniqueId": format!("{hash}:log:{i}"),
                            "hash": hash,
                            "from": "0x00000000000000000000000000000000000000b2",
                            "to": A1,
                            "category": "erc20",
                            "rawContract": {"value": format!("0x{v:x}"), "address": USDT,
                                            "decimal": "0x6"},
                            "metadata": {"blockTimestamp": "2021-01-01T00:00:00.000Z"},
                        })
                    })
                    .collect();
                let more = matching.len() > skip + take;
                let mut r = json!({"transfers": page});
                if more {
                    r["pageKey"] = json!((skip + take).to_string());
                }
                r
            }
            "alchemy_getTokenMetadata" => json!({"decimals": 6, "symbol": "USDT"}),
            m => panic!("{m}"),
        };
        Ok(json!({"jsonrpc": "2.0", "id": 1, "result": result}).to_string())
    }
}

fn scripted(rows: Vec<(u64, u64)>, cap: usize) -> (Alchemy, Arc<Scripted>) {
    let s = Arc::new(Scripted {
        rows,
        cap,
        tip: 50_000,
        calls: Mutex::new(Vec::new()),
    });
    let al = Alchemy::with_transport(
        ALCHEMY_HOST,
        "https://x",
        key_source(Some("SECRET".into())),
        s.clone(),
    )
    .unpaced();
    (al, s)
}

const A1: &str = "0x00000000000000000000000000000000000000a1";

#[tokio::test]
async fn long_histories_are_read_whole_in_pages_that_end_at_block_boundaries() {
    // 2,500 transfers, 7 per block: every 1,000-row answer ends mid-block.
    let rows: Vec<(u64, u64)> = (0..2_500u64).map(|i| (100 + i / 7, i + 1)).collect();
    let (al, _) = scripted(rows.clone(), PAGE_ROWS);
    let pages = all_pages(&al, &eth(A1), Some(&eth(USDT))).await;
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
}

#[tokio::test]
async fn a_block_with_more_rows_than_one_answer_is_read_whole() {
    // 1,200 rows in block 500, then one in 600: the page key is followed at once.
    let mut rows: Vec<(u64, u64)> = (0..1_200u64).map(|i| (500, i + 1)).collect();
    rows.push((600, 9_999));
    let (al, _) = scripted(rows, PAGE_ROWS);
    let all = joined(all_pages(&al, &eth(A1), Some(&eth(USDT))).await);
    assert_eq!(all.transfers.len(), 1_201);
}

#[tokio::test]
async fn rows_out_of_order_are_an_error_never_a_short_history() {
    struct Shuffled(Scripted);
    #[async_trait]
    impl Transport for Shuffled {
        async fn get_text(&self, s: &str, u: &str) -> Result<String> {
            self.0.get_text(s, u).await
        }
        async fn post_json_text_bearer(
            &self,
            s: &str,
            u: &str,
            b: &str,
            k: &str,
        ) -> Result<String> {
            let mut v: Value =
                serde_json::from_str(&self.0.post_json_text_bearer(s, u, b, k).await?).unwrap();
            if let Some(list) = v
                .pointer_mut("/result/transfers")
                .and_then(Value::as_array_mut)
            {
                list.reverse();
            }
            Ok(v.to_string())
        }
    }
    let rows: Vec<(u64, u64)> = (0..5u64).map(|i| (100 + i, i + 1)).collect();
    let s = Shuffled(Scripted {
        rows,
        cap: PAGE_ROWS,
        tip: 50_000,
        calls: Mutex::new(Vec::new()),
    });
    let al = Alchemy::with_transport(
        ALCHEMY_HOST,
        "https://x",
        key_source(Some("SECRET".into())),
        Arc::new(s),
    )
    .unpaced();
    let e = al
        .history(&eth(A1), Some(&eth(USDT)), None)
        .await
        .unwrap_err();
    assert!(matches!(e, ProviderError::BadResponse { .. }), "{e}");
    assert!(!e.to_string().contains("SECRET"));
}

#[tokio::test]
async fn spam_runs_cannot_hold_the_cursor_in_place() {
    // 1,500 zero-value transfers, then one real one: the pages move past the spam.
    let mut rows: Vec<(u64, u64)> = (0..1_500u64).map(|i| (100 + i / 3, 0)).collect();
    rows.push((900, 5));
    let (al, _) = scripted(rows, PAGE_ROWS);
    let all = joined(all_pages(&al, &eth(A1), Some(&eth(USDT))).await);
    assert_eq!(all.transfers.len(), 1);
    assert_eq!(all.transfers[0].block_height, 900);
}

#[tokio::test]
async fn every_call_needs_a_key_and_a_saved_key_applies_at_once() {
    let key: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let k = key.clone();
    let source: KeySource = Arc::new(move || k.lock().unwrap().clone());
    let s = Arc::new(Scripted {
        rows: vec![(100, 7)],
        cap: PAGE_ROWS,
        tip: 50_000,
        calls: Mutex::new(Vec::new()),
    });
    let al = Alchemy::with_transport(ALCHEMY_HOST, "https://x", source, s.clone()).unpaced();
    let (a, t) = (eth(A1), eth(USDT));
    let needs_key = |e: ProviderError| {
        assert!(
            matches!(&e, ProviderError::KeyRequired(m) if m.contains("Settings")),
            "{e}"
        );
        assert!(!e.should_fall_back());
    };
    needs_key(al.history(&a, Some(&t), None).await.unwrap_err());
    needs_key(al.tx(&format!("0x{}", "ab".repeat(32))).await.unwrap_err());
    needs_key(al.account(&a).await.unwrap_err());
    needs_key(al.recent(&a, None).await.unwrap_err());
    needs_key(al.token_balances(&a).await.unwrap_err());
    needs_key(al.tip_height().await.unwrap_err());
    assert!(s.calls.lock().unwrap().is_empty());
    assert_eq!(al.history_source(), ALCHEMY_HOST);

    // Key saved: answered at once.
    *key.lock().unwrap() = Some("SECRET".into());
    let page = al.history(&a, Some(&t), None).await.unwrap();
    assert_eq!(page.transfers.len(), 1);
}

#[tokio::test]
async fn requests_are_paced_to_the_compute_unit_budget() {
    let (al, _) = scripted(vec![(100, 7)], PAGE_ROWS);
    let al = Alchemy {
        cu_rate: 1_000.0,
        ..al
    };
    let start = Instant::now();
    // 5 Transfers API calls (120 each) at 1,000 units a second: at least 0.48 s.
    for _ in 0..5 {
        al.call(
            "alchemy_getAssetTransfers",
            json!([{"fromBlock": "0x0", "toBlock": "0x1",
            "maxCount": "0x1"}]),
        )
        .await
        .unwrap();
    }
    assert!(
        start.elapsed() >= Duration::from_millis(470),
        "{:?}",
        start.elapsed()
    );
}

// --- Transactions, address facts, balances, recent activity (saved real answers) ---------------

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
    let al = api("tx_swap");
    let tx = al.tx(SWAP).await.unwrap();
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
    assert_eq!(tx.fee, 170_087 * 12_037_855_994);
    assert!(tx.method.as_deref().is_some_and(|m| m.len() == 10));
    let ccv2 = tx
        .transfers
        .iter()
        .find(|t| t.from == me && t.kind == TransferKind::Token)
        .unwrap();
    assert_eq!(ccv2.asset.decimals, 18);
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
    let router = "0xe37e799d5077682fa0a244d46e5649f71457bd09";
    let zero = "0x0000000000000000000000000000000000000000";
    let unwrap: Vec<_> = tx
        .transfers
        .iter()
        .filter(|t| t.to.as_str() == WETH)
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
    assert!(tx.transfers.iter().any(|t| t.from.as_str() == WETH
        && t.to.as_str() == router
        && t.kind == TransferKind::Internal
        && t.amount.raw == 10_639_505_428_341_797));
    assert!(
        !moved
            .iter()
            .any(|m| m.1 == zero && m.4.as_deref() == Some(WETH))
    );
    // Internal transfers numbered from 1 in call order.
    let mut ints: Vec<u32> = tx
        .transfers
        .iter()
        .filter(|t| t.kind == TransferKind::Internal)
        .map(|t| t.index)
        .collect();
    ints.sort();
    assert!(ints.first().is_some_and(|i| *i >= 1));
    assert!(ints.windows(2).all(|w| w[0] < w[1]));
}

#[tokio::test]
async fn failed_transaction_pays_its_fee_and_moves_nothing() {
    let al = api("tx_failed");
    let tx = al.tx(FAILED_TX).await.unwrap();
    assert!(!tx.success);
    assert_eq!(tx.fee, 23_707 * 38_500_000_000);
    assert!(tx.transfers.is_empty());
    assert_eq!(tx.block.unwrap().height, 13_000_033);
}

/// A transaction the former second index had no logs for (block 10,081,906): the node's
/// receipt holds its USDT transfer.
#[tokio::test]
async fn transaction_with_one_usdt_log_in_block_10081906() {
    let al = api("tx_lacking_logs");
    let tx = al.tx(DC58_USDT[1]).await.unwrap();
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
async fn transaction_before_byzantium_succeeded_when_alchemy_lists_it() {
    let al = api("tx_2015");
    let tx = al.tx(FIRST_TRANSFER).await.unwrap();
    assert!(tx.success);
    assert_eq!(tx.block.as_ref().unwrap().height, 46_147);
    assert_eq!(tx.fee, 21_000 * 50_000_000_000_000);
    assert_eq!(tx.transfers.len(), 1);
    assert_eq!(tx.transfers[0].kind, TransferKind::Native);
    assert_eq!(tx.transfers[0].amount.raw, 31_337);
}

#[tokio::test]
async fn unknown_transaction_is_not_found() {
    let al = api("tx_unknown");
    let e = al.tx(&format!("0x{}", "12".repeat(32))).await.unwrap_err();
    assert!(matches!(e, ProviderError::NotFound(_)), "{e}");
}

#[tokio::test]
async fn address_facts_from_code_balance_nonce_and_lists() {
    let names = crate::Sourcify::with_transport(Arc::new(Fixtures::new("sourcify", "reader")));
    let al = api("accounts").with_names(Arc::new(names));
    let eoa = al.account(&eth(EOA)).await.unwrap();
    assert!(!eoa.is_contract);
    assert_eq!(eoa.contract_name, None);
    assert_eq!(eoa.code_hash, None);
    assert!(
        eoa.tx_count >= 30 && eoa.tx_count < 1_000,
        "{}",
        eoa.tx_count
    );
    assert!(eoa.token_transfer_count > 0);
    // Its first movement: the ether received in block 11,934,581.
    assert_eq!(eoa.first_seen, Some(1_614_365_555));
    assert!(eoa.last_seen.is_some());
    // A contract is named by its verified source on Sourcify (ADR-0024), and its code hashed.
    let seaport = al
        .account(&eth("0x00000000000000adc04c56bf30ac9d3c0aaf14dc"))
        .await
        .unwrap();
    assert!(seaport.is_contract);
    assert_eq!(seaport.contract_name.as_deref(), Some("Seaport"));
    assert_eq!(
        seaport.contract_name_source.as_deref(),
        Some("sourcify.dev")
    );
    assert_eq!(seaport.code_hash.as_ref().map(String::len), Some(66));
    // A Safe 1.1.1 proxy: its code is the factory's (ct_heuristics::account).
    let safe = al
        .account(&eth("0x1db92e2eebc8e0c075a02bea49a2935bcd2dfcf4"))
        .await
        .unwrap();
    assert_eq!(
        safe.code_hash.as_deref(),
        Some("0xaea7d4252f6245f301e540cfbee27d3a88de543af8e49c5c62405d5499fab7e5")
    );
}

/// Answers an account's facts for the busy-wallet bands: `received` top-level transfers to
/// it and `tokens` token transfers, 1,000 a request; a contract (no nonce counted).
struct Busy {
    received: usize,
    tokens: usize,
    calls: Mutex<usize>,
}

impl Busy {
    fn answer(&self, req: &Value) -> Value {
        *self.calls.lock().unwrap() += 1;
        let result = match req["method"].as_str().unwrap() {
            "eth_getCode" => json!("0x6080"),
            "eth_getBalance" => json!("0x5"),
            "eth_getTransactionCount" => json!("0x1"),
            "alchemy_getTokenMetadata" => json!({"decimals": null, "name": "", "symbol": ""}),
            "alchemy_getAssetTransfers" => {
                let q = &req["params"][0];
                let erc20 = q["category"][0] == "erc20";
                let total = if erc20 { self.tokens } else { self.received };
                let skip: usize = q["pageKey"].as_str().map_or(0, |k| k.parse().unwrap());
                let max = if q["maxCount"] == "0x1" { 1 } else { 1_000 };
                let rows: Vec<Value> = (skip..total.min(skip + max))
                    .map(|i| {
                        let hash = format!("0x{:064x}", i + if erc20 { 10_000_000 } else { 0 });
                        json!({"blockNum": "0x10", "uniqueId": if erc20 { format!("{hash}:log:{i}") } else { format!("{hash}:external") },
                               "hash": hash, "from": "0x00000000000000000000000000000000000000b2",
                               "to": A1, "category": if erc20 { "erc20" } else { "external" },
                               "rawContract": {"value": "0x1", "address": USDT},
                               "metadata": {"blockTimestamp": "2021-01-01T00:00:00.000Z"}})
                    })
                    .collect();
                let mut r = json!({"transfers": rows});
                if total > skip + max {
                    r["pageKey"] = json!((skip + max).to_string());
                }
                r
            }
            m => panic!("{m}"),
        };
        json!({"jsonrpc": "2.0", "id": req["id"], "result": result})
    }
}

#[async_trait]
impl Transport for Busy {
    async fn get_text(&self, _: &str, u: &str) -> Result<String> {
        panic!("GET {u}")
    }
    async fn post_json_text_bearer(&self, _: &str, _: &str, b: &str, _: &str) -> Result<String> {
        let req: Value = serde_json::from_str(b).unwrap();
        Ok(match req {
            Value::Array(items) => {
                Value::Array(items.iter().map(|i| self.answer(i)).collect()).to_string()
            }
            o => self.answer(&o).to_string(),
        })
    }
}

#[tokio::test]
async fn activity_is_counted_by_the_busy_wallet_bands_without_reading_everything() {
    let count = |received, tokens| async move {
        let b = Arc::new(Busy {
            received,
            tokens,
            calls: Mutex::new(0),
        });
        let al = Alchemy::with_transport(
            ALCHEMY_HOST,
            "https://x",
            key_source(Some("SECRET".into())),
            b.clone(),
        )
        .unpaced();
        let s = al.account(&eth(A1)).await.unwrap();
        let calls = *b.calls.lock().unwrap();
        (s.tx_count, s.token_transfer_count, calls)
    };
    assert_eq!(count(999, 0).await.0, 999);
    let (tx, tok, _) = count(1_000, 9_999).await;
    assert_eq!((tx, tok), (1_000, 1_000));
    // Millions of transactions: the band's floor, read only as far as 10,000.
    let (tx, tok, calls) = count(2_000_000, 50_000).await;
    assert_eq!((tx, tok), (10_000, 10_000));
    assert!(calls < 40, "{calls} requests");
}

#[tokio::test]
async fn token_balances_from_alchemy() {
    let al = api("balances");
    let b = al.token_balances(&eth(EOA)).await.unwrap();
    assert!(b.iter().all(|t| t.amount > 0 && t.asset.contract.is_some()));
}

#[tokio::test]
async fn recent_activity_newest_first_across_assets() {
    let al = api("recent");
    let me = eth(EOA);
    let mut all = Vec::new();
    let mut cursor = None;
    loop {
        let page = al.recent(&me, cursor.as_deref()).await.unwrap();
        assert!(page.fees.is_empty());
        all.extend(page.transfers);
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    let blocks: Vec<_> = all.iter().map(|t| t.block_height).collect();
    assert!(blocks.windows(2).all(|w| w[0] >= w[1]), "{blocks:?}");
    assert!(all.iter().any(|t| t.kind == TransferKind::Token));
    assert!(all.iter().any(|t| t.kind == TransferKind::Internal));
    assert!(all.iter().any(|t| t.kind == TransferKind::Native));
    assert!(all.iter().all(|t| t.from == me || t.to == me));
}

#[tokio::test]
async fn weth_history_holds_wraps_and_unwraps() {
    let al = api("weth_history");
    let me = eth(WRAPPER);
    let weth = eth(WETH);
    let page = joined(all_pages(&al, &me, Some(&weth)).await);
    assert!(page.fees.is_empty());
    assert!(page.transfers.iter().all(|t| t.kind == TransferKind::Token
        && t.asset.contract.as_ref() == Some(&weth)
        && (t.asset.symbol.as_str(), t.asset.decimals) == ("WETH", 18)
        && (t.from == me || t.to == me)));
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
    assert_eq!((t.block_height, t.index), (18_616_873, 105));
    // The balance replay never goes below zero and ends at zero.
    let mut balance: i128 = 0;
    for t in page.transfers.iter().filter(|t| t.block_height <= upto) {
        balance += if t.to == me { 1 } else { -1 } * t.amount.raw as i128;
        assert!(balance >= 0, "below zero at {}", t.tx_hash);
    }
    assert_eq!(balance, 0);
}

#[tokio::test]
async fn wrap_transaction_moves_weth_from_the_contract() {
    let al = api("tx_wrap");
    let tx = al.tx(WRAP).await.unwrap();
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

/// A bad key: HTTP 401 `Must be authenticated!` (DATA_SOURCES.md), rejected, and the key is
/// never in the error even when the answer repeats it.
#[tokio::test]
async fn a_bad_key_is_rejected_and_never_shown() {
    struct Refuses;
    #[async_trait]
    impl Transport for Refuses {
        async fn get_text(&self, _: &str, u: &str) -> Result<String> {
            panic!("GET {u}")
        }
        async fn post_json_text_bearer(
            &self,
            s: &str,
            _: &str,
            _: &str,
            key: &str,
        ) -> Result<String> {
            Err(ProviderError::Rejected {
                source_name: s.into(),
                status: 401,
                body: format!("Must be authenticated! ({key})"),
            })
        }
    }
    let al = Alchemy::with_transport(
        ALCHEMY_HOST,
        ALCHEMY_URL,
        key_source(Some("not-a-real-key".into())),
        Arc::new(Refuses),
    )
    .unpaced();
    let e = al.tip_height().await.unwrap_err();
    assert!(
        matches!(&e, ProviderError::Rejected { status: 401, .. }),
        "{e}"
    );
    assert!(!e.to_string().contains("not-a-real-key"), "{e}");
}

/// Live: needs `CT_ALCHEMY_KEY`.
#[tokio::test]
#[ignore = "live: eth-mainnet.g.alchemy.com with a real key"]
async fn live_alchemy_history() {
    let key = std::env::var("CT_ALCHEMY_KEY").expect("CT_ALCHEMY_KEY");
    let al = Alchemy::mainnet(key_source(Some(key)), crate::default_http_client().unwrap());
    let page = joined(all_pages(&al, &eth(USDC_HOLDER), Some(&eth(USDC))).await);
    assert!(page.transfers.len() >= 9);
    assert!(al.tip_height().await.unwrap() > 20_000_000);
}

/// One real deposit into each kind of canonical bridge the reader decodes (ADR-0025), with
/// what the bridge contract's event records: (transaction, log index, protocol, contract,
/// relay, depositor, recipient, token, remote token, amount). Values read from the receipts
/// by hand (2026-12-08).
#[allow(clippy::type_complexity)]
const BRIDGE_DEPOSITS: [(
    &str,
    u32,
    BridgeProtocol,
    &str,
    Option<&str>,
    &str,
    &str,
    Option<&str>,
    Option<&str>,
    u128,
); 7] = [
    // OP Mainnet: ether through the L1 standard bridge (the portal's relay of the message to
    // the L2 messenger is not a second deposit).
    (
        "0x1663b720bfc6f4ea87c68b69c4b6e899ebfb586a9ff91126fe69283b6359cddd",
        581,
        BridgeProtocol::OpStack,
        "0x99c9fc46f92e8a1c0dec1b1747d010903e884be1",
        None,
        "0xdc72cbcb44dcbeca444d4db1d7f4d9e47cdd188e",
        "0xdc72cbcb44dcbeca444d4db1d7f4d9e47cdd188e",
        None,
        None,
        6_700_000_000_000_000,
    ),
    // OP Mainnet: USDT sent by a contract for another recipient.
    (
        "0x274dd9d7e37dd2954df57f2a3ddf7a5f124f28ab5369cdc53367afb30c252095",
        55,
        BridgeProtocol::OpStack,
        "0x99c9fc46f92e8a1c0dec1b1747d010903e884be1",
        None,
        "0xf4e147db314947fc1275a8cbb6cde48c510cd8cf",
        "0x3a6a724595184dda4be69db1ce726f2ac3d66b87",
        Some(USDT),
        Some("0x94b008aa00579c1307b0ef2c499ad98a8ce58e58"),
        6_000_000_000,
    ),
    // Base: ether sent to the portal itself.
    (
        "0x97650793dc509a9049061aaaf2fcb7133a8f12007cad2011f6f1d00bb9462fd2",
        633,
        BridgeProtocol::OpStack,
        "0x49048044d57e1c92a77f79988d21fa8faf74e97e",
        None,
        "0x25fae81c1808d6db9a2c3377da110c85e4a04999",
        "0x25fae81c1808d6db9a2c3377da110c85e4a04999",
        None,
        None,
        500_000_000_000_000,
    ),
    // Arbitrum One: ether at the delayed inbox; the bridge names the sender as aliased.
    (
        "0x6ee7309de9a4a500abaf63fde963c23362ab6bc8f419776e4c0f4d3d48e78ec1",
        481,
        BridgeProtocol::Arbitrum,
        "0x4dbd4fc535ac27206064b68ffcf827b0a60bab3f",
        Some("0x8315177ab297ba92a06054ce80a67ed4dbd7ed3a"),
        "0x60115478cc52b5f7c07502867d3c1c3ef808ccec",
        "0x4f005478cc52b5f7c07502867d3c1c3ef808bbdb",
        None,
        None,
        46_290_803_879_705_747_747,
    ),
    // Arbitrum One: PENDLE through the gateway router to the standard ERC-20 gateway.
    (
        "0x251b89116ae0b27d984118dd9d5b5510db8cb7ade80c9bf8576e95d57b008cb4",
        83,
        BridgeProtocol::Arbitrum,
        "0xa3a7b6f88361f48403514059f1f16c8e78d60eec",
        None,
        "0x6df5c685568bd5ddb77644803b147d3122a5ad5e",
        "0x6df5c685568bd5ddb77644803b147d3122a5ad5e",
        Some("0x808507121b80c02388fad14726482e061b8da827"),
        None,
        0x00c2_b195_dd13_199d_4400,
    ),
    // Polygon PoS: ether through the root chain manager, locked by the ether predicate.
    (
        "0x6774b5269eea0e011770f766d5289e5c4945ab971db3f5c85611f6fced57eb91",
        585,
        BridgeProtocol::PolygonPos,
        "0x8484ef722627bf18ca5ae6bcf031c23e6e922b30",
        None,
        "0x85b893365f37ce0f4e11119b316b76430d813222",
        "0x85b893365f37ce0f4e11119b316b76430d813222",
        None,
        None,
        200_000_000_000_000,
    ),
    // Polygon PoS: APE locked by the ERC-20 predicate.
    (
        "0x0592ad1f875171d05b69bff9aa253f59048df4646da59dd508aadf9b5bd6166b",
        10,
        BridgeProtocol::PolygonPos,
        "0x40ec5b33f54e0e8a33a975908c5ba1c14e5bbbdf",
        None,
        "0x8b8f3ceebbf3181f99b8818c58872b05c0ab89d1",
        "0x8b8f3ceebbf3181f99b8818c58872b05c0ab89d1",
        Some("0x4d224452801aced8b2f0aebe155379bb5d594381"),
        None,
        0x00e9_bfe5_2416_5040_9230,
    ),
];

#[tokio::test]
async fn bridge_deposits_from_receipts() {
    let al = api("bridges");
    for (hash, index, protocol, contract, relay, depositor, recipient, token, remote, amount) in
        BRIDGE_DEPOSITS
    {
        let tx = al.tx(hash).await.unwrap();
        let arrival = tx.bridge_deposits.as_ref().unwrap()[0].arrival.clone();
        eprintln!("ARRIVAL {hash} {arrival:?}");
        assert_eq!(
            tx.bridge_deposits.unwrap(),
            vec![BridgeDeposit {
                index,
                protocol,
                contract: eth(contract),
                relay: relay.map(eth),
                depositor: Some(eth(depositor)),
                recipient: recipient.to_string(),
                token: token.map(eth),
                remote_token: remote.map(str::to_string),
                amount,
                fee: Default::default(),
                arrival: arrival.clone(),
                to_chain: None,
                withdrawal: None,
                swap: None,
                wormhole: None,
            }],
            "{hash}"
        );
        // The deposit's asset and amount are those of a transfer into the bridge.
        let into: Vec<_> = tx
            .transfers
            .iter()
            .filter(|t| {
                t.asset.contract.as_ref().map(|c| c.as_str()) == token && t.amount.raw == amount
            })
            .collect();
        assert!(!into.is_empty(), "{hash}: no transfer of the deposit");
    }
}

#[tokio::test]
async fn bridge_deposits_of_an_aggregator_batch() {
    // One transaction of a bridge aggregator (block 26,587,335) that sends funds to many
    // bridges at once. Only one of them is a standard-bridge deposit: WBTC to Arbitrum One for
    // 0xe35e…5f2a. The rest are messages to the OP Stack chains' L2 messengers (the portal's
    // relay to the messenger is not a deposit), an Across fill and zkSync, not decoded.
    let al = api("bridges-batch");
    let tx = al
        .tx("0x65827c4383c6001ad1edd02566168d48efacdd886b22e4a882e2ce5fe7519d7b")
        .await
        .unwrap();
    assert_eq!(
        tx.bridge_deposits.unwrap(),
        vec![BridgeDeposit {
            index: 657,
            protocol: BridgeProtocol::Arbitrum,
            contract: eth("0xa3a7b6f88361f48403514059f1f16c8e78d60eec"),
            relay: None,
            depositor: Some(eth("0xc186fa914353c44b2e33ebe05f21846f1048beda")),
            recipient: "0xe35e9842fceaca96570b734083f4a58e8f7c5f2a".into(),
            token: Some(eth("0x2260fac5e5542a773aa44fbcfedf7c193bc2c599")),
            remote_token: None,
            amount: 4_385_310,
            fee: Default::default(),
            arrival: None,
            to_chain: None,
            withdrawal: None,
            swap: None,
            wormhole: None,
        }]
    );
}

/// One real deposit into each kind of bridge record ADR-0028 adds, as the receipt's event
/// records it, read from the receipts by hand (2026-12-09).
fn more_bridge_deposits() -> Vec<(&'static str, BridgeDeposit)> {
    #[allow(clippy::too_many_arguments)]
    fn d(
        index: u32,
        protocol: BridgeProtocol,
        contract: &str,
        depositor: &str,
        recipient: &str,
        token: Option<&str>,
        remote: Option<&str>,
        amount: u128,
        fee: DepositFee,
    ) -> BridgeDeposit {
        BridgeDeposit {
            index,
            protocol,
            contract: eth(contract),
            relay: None,
            depositor: Some(eth(depositor)),
            recipient: recipient.into(),
            token: token.map(eth),
            remote_token: remote.map(str::to_string),
            amount,
            fee,
            arrival: None,
            to_chain: None,
            withdrawal: None,
            swap: None,
            wormhole: None,
        }
    }
    let unstated = DepositFee {
        unstated: true,
        ..DepositFee::default()
    };
    let stated = |f: u128| DepositFee {
        stated: Some(f),
        ..DepositFee::default()
    };
    const SCROLL_ETH: &str = "0x7f2b8c31f88b6006c382775eea88297ec1e3e905";
    const RONIN: &str = "0x64192819ac13ef72bf6b5ae239ac672b43a9af08";
    const RONIN_WETH: &str = "0xc99a6a985ed2cac1ef41640596c5a5f9f4e19ef5";
    let mut retryable = d(
        43,
        BridgeProtocol::Arbitrum,
        "0x4dbd4fc535ac27206064b68ffcf827b0a60bab3f",
        // The sender as the bridge names it (aliased); the refund address too.
        "0x99e8d252b614606cf2a0b063b94ef593314cc3b6",
        "0x88d7d252b614606cf2a0b063b94ef593314cb2a5",
        None,
        None,
        2_000_000_000_000_000,
        DepositFee {
            stated: Some(4_351_174_685_600),
            unstated: false,
            refund_to: Some("0x99e8d252b614606cf2a0b063b94ef593314cc3b6".into()),
        },
    );
    retryable.relay = Some(eth("0x8315177ab297ba92a06054ce80a67ed4dbd7ed3a"));
    vec![
        // Scroll: ether through the gateway router (the event names the depositor, not the
        // router); the transfer also paid the messaging fee, the rest refunded.
        (
            "0x59f2c947f79ac1cd534b331917a6c25ead145dffaf43eb2a950a8c011ca02173",
            d(
                195,
                BridgeProtocol::Scroll,
                SCROLL_ETH,
                "0x31c77d9fd5b5a15f402733e5c571da529fd797e8",
                "0x31c77d9fd5b5a15f402733e5c571da529fd797e8",
                None,
                None,
                10_537_079_138_522_130,
                unstated.clone(),
            ),
        ),
        // Scroll: ether at the ether gateway itself, for another recipient.
        (
            "0x91ca03f79456915dd8b5bc17fa284c13d648aee0ec6e80e6a72663fe939360b6",
            d(
                243,
                BridgeProtocol::Scroll,
                SCROLL_ETH,
                "0xcba6efccec3ee12f078f78eee8c0d7505b0941b2",
                "0xe218e382f28a094f9f64e903ee3cb1750a7f204b",
                None,
                None,
                1_000_000_000_000_000,
                unstated.clone(),
            ),
        ),
        // Scroll: USDT through the router to the standard token gateway.
        (
            "0x1286afaca20032cfb180cccbebc5c29753dd0a98fe32d561eb2c2b7d178d5356",
            d(
                163,
                BridgeProtocol::Scroll,
                "0xd8a791fe2be73eb6e6cf1eb0cb3f36adc9b3f8f9",
                "0xb73bff9616752a17928400554d463e1b3e66691c",
                "0xb73bff9616752a17928400554d463e1b3e66691c",
                Some(USDT),
                Some("0xf55bec9cafdbe8730f096aa55dad6d22d44099df"),
                1_300_000_000,
                DepositFee::default(),
            ),
        ),
        // Scroll: WETH through the WETH gateway.
        (
            "0xedc2857fa3763c4b94977cfaf010b900c29ffe1eaa03f200ef9c9cabe76d107e",
            d(
                580,
                BridgeProtocol::Scroll,
                "0x7ac440cae8eb6328de4fa621163a792c1ea9d4fe",
                "0xfcfcc3065204b7b31928d1f548892ecf80550bbc",
                "0xfcfcc3065204b7b31928d1f548892ecf80550bbc",
                Some(WETH),
                Some("0x5300000000000000000000000000000000000004"),
                14_000_000_000_000_000,
                DepositFee::default(),
            ),
        ),
        // Linea: 3 ether through the message service, no fee.
        (
            "0x9ac5ae5267ad26adaaa7fcbf7b5e907522d8d86006d468b833fbe48328c00ddb",
            d(
                568,
                BridgeProtocol::Linea,
                "0xd19d4b5d358258f05d7b411e21a1460d11b0876f",
                "0x092de8b45b1fa8715bef661220b9ad16434da111",
                "0x092de8b45b1fa8715bef661220b9ad16434da111",
                None,
                None,
                3_000_000_000_000_000_000,
                DepositFee::default(),
            ),
        ),
        // Linea: WBTC through the token bridge (its message to the L2 token bridge carries no
        // ether and is not a second deposit).
        (
            "0x8189d2f3ba34dd1c3765ad4e6851bb7066e5e600d6a53c6047df29963fb7ae6d",
            d(
                128,
                BridgeProtocol::Linea,
                "0x051f1d88f0af5763fb888ec4378b4d8b29ea3319",
                "0x07ae8551be970cb1cca11dd7a11f47ae82e70e67",
                "0x07ae8551be970cb1cca11dd7a11f47ae82e70e67",
                Some("0x2260fac5e5542a773aa44fbcfedf7c193bc2c599"),
                None,
                9_969,
                DepositFee::default(),
            ),
        ),
        // Starknet: ether through StarkGate, the message fee paid with it.
        (
            "0xcd883815866bac84ad35afaec9480685b99efd2f47a9e2aa482204daea8b8428",
            d(
                110,
                BridgeProtocol::Starknet,
                "0xae0ee0a63a2ce6baeeffe56e7714fb4efe48d419",
                "0xad848540b42a960aacedc057c25a9a29f8be182c",
                "0x0312ad9da7b2ed73951926b9a948e2faec59afc0bdfdbf84860b40aa6663c57a",
                None,
                None,
                165_018_241_861_808_260,
                stated(50_000_000_000_000),
            ),
        ),
        // Starknet: USDC through its StarkGate bridge (the fee paid in ether, apart).
        (
            "0x2d86e1c27fc696058345543f65acaf875f3cca0cb0dbfb2d440dce36128847f9",
            d(
                374,
                BridgeProtocol::Starknet,
                "0xf6080d9fbeebcd44d89affbfd42f098cbff92816",
                "0x6aa99b850f71fb9f5d3bc3a9d87791be13fd64b7",
                "0x00b372639785ba592bd52ecdc085726ce1516fe122bcd592a2fcba452be332a0",
                Some(USDC),
                None,
                96_384_217,
                DepositFee::default(),
            ),
        ),
        // Ronin: 50 ether, for another recipient (the gateway names WETH; paid in ether).
        (
            "0x40af201108925168e2fe3303357b856f7eebaeab8e50b021866d3ba49e061bff",
            d(
                487,
                BridgeProtocol::Ronin,
                RONIN,
                "0xb497070466dc15fa6420b4781bb0352257146495",
                "0xd53000053e91597add02e491536628c40c9072d8",
                None,
                Some(RONIN_WETH),
                50_000_000_000_000_000_000,
                DepositFee::default(),
            ),
        ),
        // Ronin: 1 WETH, paid in WETH.
        (
            "0xcaac5fc1d5f24803e68625194fc58fb7ff1a7e88bc5cefb744400f568d7cf4eb",
            d(
                354,
                BridgeProtocol::Ronin,
                RONIN,
                "0xe69f81b825d7dc31ee9becef4dbeab5cf30e3abb",
                "0xe69f81b825d7dc31ee9becef4dbeab5cf30e3abb",
                Some(WETH),
                Some(RONIN_WETH),
                1_000_000_000_000_000_000,
                DepositFee::default(),
            ),
        ),
        // Ronin: USDC.
        (
            "0xcf7c15978c210988ee54538d72da9c7bae9faf23235092e9234a604277c66530",
            d(
                71,
                BridgeProtocol::Ronin,
                RONIN,
                "0xf70da97812cb96acdf810712aa562db8dfa3dbef",
                "0xf70da97812cb96acdf810712aa562db8dfa3dbef",
                Some(USDC),
                Some("0x0b7007c13325c48911f73a2dad5fa5dcbf808adc"),
                10_990_981_160,
                DepositFee::default(),
            ),
        ),
        // Arbitrum One: a retryable ticket carrying 0.002 ether to its sender, calling
        // nothing.
        (
            "0x422f6d428ce26cffd150fec74f9f06de9193f7d6777e2bd00801292b2a97d2b5",
            retryable,
        ),
    ]
}

#[tokio::test]
async fn more_bridge_deposits_from_receipts() {
    let al = api("bridges-more");
    for (hash, expected) in more_bridge_deposits() {
        let tx = al.tx(hash).await.unwrap();
        assert_eq!(
            tx.bridge_deposits.unwrap(),
            vec![expected.clone()],
            "{hash}"
        );
        // A transfer into the bridge of the deposit's asset paid for it.
        let paid = tx.transfers.iter().any(|t| {
            t.asset.contract == expected.token && expected.fee.covers(expected.amount, t.amount.raw)
        });
        assert!(paid, "{hash}: no transfer paid for the deposit");
    }
    // A retryable ticket that calls a contract (the WETH gateway's, carrying the ether it
    // unwrapped): not ether for its `to`; only the gateway's own record is a deposit.
    let tx = al
        .tx("0x2152242b64f9eeb0e01b784a0eb199bc4df90f2e70b69b9880ccdf3cb7680d83")
        .await
        .unwrap();
    let deposits = tx.bridge_deposits.unwrap();
    assert!(deposits.iter().all(|d| d.token.is_some()), "{deposits:#?}");
}

// ---- ZKsync (ADR-0030) -------------------------------------------------------------------

const ZK_ASSET_ROUTER: &str = "0x8829ad80e425c646dab305381ff105169feece56";
const ZK_SHARED_BRIDGE: &str = "0xd7f9f54194c633f36ccd5f3da84ad4a1c38cb2cb";
const ZK_TOKEN_VAULT: &str = "0xbed1eb542f9a5aa6419ff3deb921a372681111f6";
const ZK_LEGACY_BRIDGE: &str = "0x57891966931eb4bb6fb81430e6ce0a03aabde063";
const ZK_ERA: &str = "0x32400084c286cf3e17e7b677ea9583e60a000324";
const ZK_ABSTRACT: &str = "0x2edc71e9991a962c7fe172212d1aa9e50480fbb9";
const ABSTRACT_DEPOSIT: &str = "0x90a9c988fe174474b1c302991f1a618931363742a1a54403e40d0c8c0fe64e10";

/// ZKsync deposits of every layout, each with the one record its receipt holds (values read
/// off the raw logs).
fn zksync_deposits() -> Vec<(&'static str, BridgeDeposit)> {
    fn zk(
        index: u32,
        contract: &str,
        depositor: &str,
        recipient: &str,
        token: Option<&str>,
        amount: u128,
        to_chain: Option<(u64, Option<&str>)>,
    ) -> BridgeDeposit {
        BridgeDeposit {
            index,
            protocol: BridgeProtocol::Zksync,
            contract: eth(contract),
            relay: None,
            depositor: Some(eth(depositor)),
            recipient: recipient.into(),
            token: token.map(eth),
            remote_token: None,
            amount,
            fee: DepositFee::default(),
            arrival: None,
            withdrawal: None,
            to_chain: to_chain.map(|(id, c)| ToChain {
                id,
                contract: c.map(eth),
                numbering: Default::default(),
            }),
            swap: None,
            wormhole: None,
        }
    }
    // Ether: what the chain's request mints beyond its value pays for it there, the rest
    // refunded to the refund recipient.
    let ether = |index, contract, who: &str, amount, fee, chain: Option<(u64, &str)>| {
        let mut d = zk(
            index,
            contract,
            who,
            who,
            None,
            amount,
            chain.map(|(id, c)| (id, Some(c))),
        );
        d.fee = DepositFee {
            stated: Some(fee),
            unstated: false,
            refund_to: Some(who.into()),
        };
        d
    };
    vec![
        // Abstract (chain 2741), through the Bridgehub: the asset router's record and
        // Abstract's own request.
        (
            ABSTRACT_DEPOSIT,
            ether(
                148,
                ZK_ASSET_ROUTER,
                "0xc6bef46812be1a6ae319fc6f8d9bff89a7cbf1b4",
                260_000_000_000_000_000,
                122_001_646_367_165,
                Some((2741, ZK_ABSTRACT)),
            ),
        ),
        // Era, at Era's own contract (its request logged before the asset router's record).
        (
            "0xe5a4bb584a9e237d1d48dcdd641dc7bb7e04b3a87d69cfb1bb393907b4660227",
            ether(
                299,
                ZK_ASSET_ROUTER,
                "0x33fc2046b56497c4644c23bf26ce06a913e70429",
                5_500_000_000_000_000_000,
                326_469_750_000_000,
                Some((324, ZK_ERA)),
            ),
        ),
        // Era, through the Bridgehub before the asset router (the shared bridge's record).
        (
            "0xd52ce4925b24322883a1f9f242ea7127bcca52bbdd07f042f97c13a3d989ff87",
            ether(
                330,
                ZK_SHARED_BRIDGE,
                "0x8d25687829d6b85d9e0020b8c89e3ca24de20a89",
                10_000_000_000_000_000,
                154_611_490_877_805,
                Some((324, ZK_ERA)),
            ),
        ),
        // Era before the shared bridge: its contract's request alone.
        (
            "0xe5aa256ac584422dd1aee7da47a59ee8649c78b355bca35adfc6589f86db1aaa",
            ether(
                166,
                ZK_ERA,
                "0x0347782411d6b98108b0a90d733958005238abf7",
                4_145_500_000_000_000_000,
                367_151_954_618_902,
                None,
            ),
        ),
        // USDT into GRVT (chain 325, whose currency is not ether): the vault's burn.
        (
            "0x18aca3047aca0454cb749208adff3a980fb8c2e8d27deae4a97cb66a475acd70",
            zk(
                40,
                ZK_TOKEN_VAULT,
                "0xe17aed2fc55f4a876315376ffa49fe6358113a65",
                "0x523049e4004ae53b2d7503ffc4a4ee6e5aa7ddc6",
                Some(USDT),
                10_000_000_000,
                Some((325, None)),
            ),
        ),
        // USDC into Era through the legacy bridge: the vault's burn, not again the legacy
        // bridge's `DepositInitiated` of the same deposit.
        (
            "0x1646210117e392add50a3466392ab03a413a1dd3f543c703e674e56b501b2c89",
            zk(
                734,
                ZK_TOKEN_VAULT,
                "0x15ada3ed38e94f197717c3e973d8f091802097c8",
                "0x0f9c0dcd7d751113b7d0a52c2360b099a8dcc251",
                Some(USDC),
                1_000_000_000,
                Some((324, None)),
            ),
        ),
        // A token into Cronos zkEVM (chain 388) before the vault: the shared bridge's record.
        (
            "0xc81586afcf21ec0247c964fc85b881a06fbdbc18c635f53c6e57e9d80b215b7c",
            zk(
                488,
                ZK_SHARED_BRIDGE,
                "0x3766eb5f07dbc60d39a2059a9a29fd9b7d3c356d",
                "0xe1f5d6d5180df2eaaf9806f23f4b104866558d4c",
                Some("0xfa59075dfce274e028b58bddfcc3d709960f594a"),
                89_667_675_172_445_097_144_039,
                Some((388, None)),
            ),
        ),
        // USDT into Era through the legacy bridge before the shared bridge.
        (
            "0x9829c6c715f1b33fa6c1ed984f9766c4311154258cfc1497a51e94af70c87e59",
            zk(
                155,
                ZK_LEGACY_BRIDGE,
                "0x428ab2ba90eba0a4be7af34c9ac451ab061ac010",
                "0x428ab2ba90eba0a4be7af34c9ac451ab061ac010",
                Some(USDT),
                15_648_657_948,
                None,
            ),
        ),
    ]
}

#[tokio::test]
async fn zksync_deposits_from_receipts() {
    let al = api("bridges-zksync");
    for (hash, expected) in zksync_deposits() {
        let tx = al.tx(hash).await.unwrap();
        assert_eq!(
            tx.bridge_deposits.unwrap(),
            vec![expected.clone()],
            "{hash}"
        );
        let paid = tx.transfers.iter().any(|t| {
            t.asset.contract == expected.token && expected.fee.covers(expected.amount, t.amount.raw)
        });
        assert!(paid, "{hash}: no transfer paid for the deposit");
    }
}

/// A chain contract the Bridgehub does not name for the record's chain id is not that chain's:
/// its request names no recipient of this deposit.
#[tokio::test]
async fn a_zksync_request_of_another_contract_is_not_the_chains() {
    let al = api("bridges-zksync");
    let tx = al.tx(ABSTRACT_DEPOSIT).await.unwrap();
    let real = tx.bridge_deposits.unwrap().remove(0);
    let mut other = real.clone();
    other.to_chain.as_mut().unwrap().contract = Some(eth(ZK_ERA));
    let block = tx.block.as_ref().unwrap().height;
    let kept = al
        .confirm_zk_chains(vec![real.clone(), other], block)
        .await
        .unwrap();
    assert_eq!(kept, vec![real]);
}

// ---- Hop (ADR-0031) -------------------------------------------------------------------

const HOP_ETH: &str = "0xb8901acb165ed027e32754e0ffe830802919727f";

/// Real deposits into Hop's Ethereum bridges, and what their records say (2026-12-09).
fn hop_deposits() -> Vec<(&'static str, BridgeDeposit)> {
    let hop = |index, bridge: &str, recipient: &str, token: Option<&str>, amount, fee, chain| {
        BridgeDeposit {
            index,
            protocol: BridgeProtocol::Hop,
            contract: eth(bridge),
            relay: None,
            depositor: None,
            recipient: recipient.into(),
            token: token.map(eth),
            remote_token: None,
            amount,
            fee: DepositFee {
                stated: (fee > 0).then_some(fee),
                ..DepositFee::default()
            },
            arrival: None,
            withdrawal: None,
            to_chain: Some(ToChain {
                id: chain,
                contract: None,
                numbering: Default::default(),
            }),
            swap: None,
            wormhole: None,
        }
    };
    let deposits = vec![
        // Ether to Arbitrum Nova, sent directly (with Arbitrum's inbox records of Hop's
        // message, which are not a deposit of ether).
        (
            "0x118962444151a07f61cd2ea1350b5d138757d8ce4ec74683e3143c195653a215",
            hop(
                362,
                HOP_ETH,
                "0x824b61d425105bc76311ccdf9d1f323d8ad027d0",
                None,
                100_000_000_000_000,
                0,
                42170,
            ),
        ),
        // Ether to Polygon through a router (the bridge's caller is the router).
        (
            "0xafcf201d07e3b7065ecf14196d27d2f7e54ca370d19dd3141833d2e0650fe56d",
            hop(
                297,
                HOP_ETH,
                "0xa4d840c5861bd43dff4a29fb84cf92ccc421f11b",
                None,
                1_039_827_924_748_313,
                0,
                137,
            ),
        ),
        // Ether to Polygon zkEVM.
        (
            "0x0e6a920b3b1883a5e9eb3d35bdeafc2c6eb0cecf29281ee217fdcf8a55a25a39",
            hop(
                1212,
                HOP_ETH,
                "0x7e7984eb55f963d67c396780ea2ad1a60f6fe616",
                None,
                3_500_000_000_000_000,
                0,
                1101,
            ),
        ),
        // USDC to Gnosis for another recipient, through a contract, with a relayer fee of
        // 0.01 USDC out of 299.703769.
        (
            "0x1a141d0f64150f73b08ad2cdf9359aedd0a46bc0e5f2b819ea23bcce714b45ca",
            hop(
                394,
                "0x3666f603cc164936c1b87e207f36beba4ac5f18a",
                "0x641e4ddecb022690bf3d628ffc893e4638d7889e",
                Some(USDC),
                299_693_769,
                10_000,
                100,
            ),
        ),
        // USDT to Polygon after a swap through an aggregator.
        (
            "0xf16139e0fb8c7e5ff2585b988b8fea5ff735925a17a74f0cfaad8818790f81b8",
            hop(
                109,
                "0x3e4a3a4796d16c0cd582c382691998f7c06420b6",
                "0x45749a6e737775728f829301bc6fe55437eeb49f",
                Some(USDT),
                436_963,
                0,
                137,
            ),
        ),
        // DAI to Gnosis.
        (
            "0x98d219b4228c40093edff01a72facb8a9d6092682aac0606f39213bedf6131e5",
            hop(
                395,
                "0x3d4cc8a61c7528fd86c55cfe061a78dcba48edd1",
                "0x25d35319c82ce73b2a700173344d96addf1cb1e5",
                Some("0x6b175474e89094c44da98b954eedeac495271d0f"),
                62_993_942_473_360_956_661,
                0,
                100,
            ),
        ),
        // HOP to Base.
        (
            "0xb247c67efdcf465863ce3079363e8079d2eb893ac889eb7ce38422887e6d63cb",
            hop(
                336,
                "0x914f986a44acb623a277d6bd17368171fcbe4273",
                "0x6dc557ac0a20cd894a011c57f6d743565b6d0537",
                Some("0xc5102fe9359fd9a28f877a67e36b0f050d81a3cc"),
                310_065_198_656_014_218_456_898,
                0,
                8453,
            ),
        ),
    ];
    // What each record asks Hop's bridge there to swap the h-token for (amountOutMin,
    // deadline, as recorded); the HOP deposit asks for none.
    let swaps = [
        (
            "0x118962444151a07f61cd2ea1350b5d138757d8ce4ec74683e3143c195653a215",
            "99500000000000",
            "1793128529",
        ),
        (
            "0xafcf201d07e3b7065ecf14196d27d2f7e54ca370d19dd3141833d2e0650fe56d",
            "1027697219657403",
            "1786639879000",
        ),
        (
            "0x0e6a920b3b1883a5e9eb3d35bdeafc2c6eb0cecf29281ee217fdcf8a55a25a39",
            "2480975647466618",
            "1784143662",
        ),
        (
            "0x1a141d0f64150f73b08ad2cdf9359aedd0a46bc0e5f2b819ea23bcce714b45ca",
            "298205250",
            "1717861425242",
        ),
        (
            "0xf16139e0fb8c7e5ff2585b988b8fea5ff735925a17a74f0cfaad8818790f81b8",
            "435079",
            "1753379315",
        ),
        (
            "0x98d219b4228c40093edff01a72facb8a9d6092682aac0606f39213bedf6131e5",
            "62443613846350346915",
            "1780783683",
        ),
    ];
    deposits
        .into_iter()
        .map(|(hash, mut d)| {
            d.swap = swaps
                .iter()
                .find(|(h, ..)| *h == hash)
                .map(|(_, min_out, deadline)| SwapAsk {
                    indexes: None,
                    min_out: (*min_out).into(),
                    deadline: (*deadline).into(),
                });
            (hash, d)
        })
        .collect()
}

/// Each record, and the transaction's one transfer of its asset into the bridge, which paid
/// it: the record's amount and fee (the rule for records without a depositor, ADR-0031).
#[tokio::test]
async fn hop_deposits_from_receipts() {
    let al = api("bridges-hop");
    for (hash, expected) in hop_deposits() {
        let tx = al.tx(hash).await.unwrap();
        assert_eq!(
            tx.bridge_deposits.unwrap(),
            vec![expected.clone()],
            "{hash}"
        );
        let into: Vec<&Transfer> = tx
            .transfers
            .iter()
            .filter(|t| t.asset.contract == expected.token && t.to == expected.contract)
            .collect();
        assert_eq!(into.len(), 1, "{hash}: {into:?}");
        assert!(
            expected.fee.covers(expected.amount, into[0].amount.raw),
            "{hash}"
        );
    }
}

/// Real deposits into Hop's CCTP bridge for USDC, and what their records say (2026-12-09):
/// the amount less Hop's fee is what Circle burns for the recipient.
fn hop_cctp_deposits() -> Vec<(&'static str, BridgeDeposit)> {
    let cctp = |index, recipient: &str, amount, fee, chain| BridgeDeposit {
        index,
        protocol: BridgeProtocol::HopCctp,
        contract: eth("0x7e77461ca2a9d82d26fd5e0da2243bf72ea45747"),
        relay: None,
        depositor: None,
        recipient: recipient.into(),
        token: Some(eth(USDC)),
        remote_token: None,
        amount,
        fee: DepositFee {
            stated: Some(fee),
            ..DepositFee::default()
        },
        arrival: None,
        withdrawal: None,
        to_chain: Some(ToChain {
            id: chain,
            contract: None,
            numbering: Default::default(),
        }),
        swap: None,
        wormhole: None,
    };
    vec![
        // To OP Mainnet, Base, Polygon and Arbitrum One, sent directly by the recipient.
        (
            "0x7935f422e57b9409850c8d6a63b41021d5c30946db46da0a7a962804416c67d4",
            cctp(
                1053,
                "0x946a89180365d054677d10b1a73235c0bee6734f",
                1_990_000,
                10_000,
                10,
            ),
        ),
        (
            "0x619bea6267e5a48586f341a97f89224076149f59cf1ab555a2e9f42b31ec5ab6",
            cctp(
                127,
                "0xcf2272205cc0cf96cfbb9dd740bd681d1e86901e",
                90_000,
                10_000,
                8453,
            ),
        ),
        (
            "0xddeaade58d1f14f59ecb6c71cef4da89cd287b834f6aacb12901d390f74cae05",
            cctp(
                602,
                "0x2bf6ade2711d3285778ac9b6a17d09b36a0baf9c",
                218_519_062,
                10_123,
                137,
            ),
        ),
        (
            "0x60c9842c6be7e66e056f50fff80eb872dd71b6de81c17fec45bfca2b1cf2f65a",
            cctp(
                429,
                "0xb552fad4e2d40d4174d4b564e82b7632eda81263",
                99_989_877,
                10_123,
                42161,
            ),
        ),
        // To Base through an aggregator's contract, which paid the bridge after taking its
        // own fee.
        (
            "0x2ba23b18ef8fec8055e92b0392aea9484c53ad3fe2e803375e2a418a48dcdb0a",
            cctp(
                583,
                "0xa851a68474717014cf77d7c4ca428293dad84a95",
                149_240_000,
                10_000,
                8453,
            ),
        ),
    ]
}

/// Each CCTP record, read with Circle's burn in its receipt, and the transaction's one transfer
/// of USDC into the bridge, which paid it (ADR-0031).
#[tokio::test]
async fn hop_cctp_deposits_from_receipts() {
    let al = api("bridges-hop-cctp");
    for (hash, expected) in hop_cctp_deposits() {
        let tx = al.tx(hash).await.unwrap();
        assert_eq!(
            tx.bridge_deposits.unwrap(),
            vec![expected.clone()],
            "{hash}"
        );
        let into: Vec<&Transfer> = tx
            .transfers
            .iter()
            .filter(|t| t.asset.contract == expected.token && t.to == expected.contract)
            .collect();
        assert_eq!(into.len(), 1, "{hash}: {into:?}");
        assert!(
            expected.fee.covers(expected.amount, into[0].amount.raw),
            "{hash}"
        );
    }
}

// ---- Synapse (ADR-0032) ----------------------------------------------------------------

const SYNAPSE_TXS: [&str; 8] = [
    "0xe74b220b3a480749e31475a878c68260d3f704901f390ce405418b40c554e810",
    "0xdf2c31be48b0ea660350154fd9de7222fd1adacde51c262f9347a69fc6c1b3cf",
    "0xb3d7a41846ca046b20b0d0796101afdf5bde0349da5a649b782f626e617ad82f",
    "0x3c2f5c188c5ad0a57a9ead203d226f02a074d5f44fd6d1c3bd01b99567f0e73a",
    "0x2fd80bc7e85ee17880473aa341e3bc87432fdeb4c0c03379238da153b3b9bac5",
    "0x214830b98eb1b8b183a111e8e6e453449e5586d109e64c103f97f938c307302d",
    "0x04a137ffc4eaa889e9b87bd1e7bd1790d69dc7bc18518707cfec54ab8034ab00",
    "0x5827a78a0b68d2d274e5fe7c75eee3587beed284fa5c72526ead6640dfdbf058",
];

/// What Synapse's records in `SYNAPSE_TXS` say (2026-12-09): the zap, the earlier Nerve zap
/// and the router each pass the caller's funds to the bridge, which records them; ether is
/// wrapped first and recorded as WETH; stablecoins are first turned into nUSD in Synapse's
/// pool. No depositor, no fee on Ethereum. The last transaction redeems (burns) SYN through
/// the router: no record is read.
fn synapse_deposits() -> Vec<Option<BridgeDeposit>> {
    const NUSD: &str = "0x1b84765de8b7566e4ceaf4d0fd3c5af52d3dde4f";
    // The swap a record asks for: the pool's token indexes, the minimum out, the deadline.
    let syn = |index,
               swap: Option<([u8; 2], &str, &str)>,
               recipient: &str,
               token: &str,
               amount,
               chain| {
        Some(BridgeDeposit {
            index,
            protocol: if swap.is_some() {
                BridgeProtocol::SynapseAndSwap
            } else {
                BridgeProtocol::Synapse
            },
            contract: eth("0x2796317b0ff8538f253012862c06787adfb8ceb6"),
            relay: None,
            depositor: None,
            recipient: recipient.into(),
            token: Some(eth(token)),
            remote_token: None,
            amount,
            fee: DepositFee::default(),
            arrival: None,
            withdrawal: None,
            to_chain: Some(ToChain {
                id: chain,
                contract: None,
                numbering: Default::default(),
            }),
            swap: swap.map(|(indexes, min_out, deadline)| SwapAsk {
                indexes: Some(indexes),
                min_out: min_out.into(),
                deadline: deadline.into(),
            }),
            wormhole: None,
        })
    };
    let weth = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
    vec![
        // nUSD through the zap to Metis.
        syn(
            255,
            None,
            "0xa242b590f63941749be337eed817af40b61fdd7c",
            NUSD,
            44_435_479_483_210_673_797_917,
            1088,
        ),
        // FRAX through the router to Moonriver.
        syn(
            286,
            None,
            "0x14d0447f49bf52f76138cbeb313c147cfa372a28",
            "0x853d955acef822db058eb8505911ed77f175b99e",
            10_000_000_000_000_000_000,
            1285,
        ),
        // Ether through the router (which calls itself with it), wrapped, to Arbitrum.
        syn(
            148,
            None,
            "0x6ac898e0d2b3abc5b41a37959732ec235bfc0731",
            weth,
            2_630_000_000_000_000_000,
            42161,
        ),
        // Ether through the zap, wrapped, deposited to be swapped on Arbitrum.
        syn(
            177,
            Some(([0, 1], "46927145550128390", "1681000209")),
            "0xc84c3fefdc10a3a888057aa5167fd2e9522eb21a",
            weth,
            48_000_000_000_000_000,
            42161,
        ),
        // The same through the earlier Nerve zap.
        syn(
            225,
            Some(([0, 1], "0", "1631664896")),
            "0x0af91fa049a7e1894f480bfe5bba20142c6c29a9",
            weth,
            8_000_000_000_000_000,
            42161,
        ),
        // USDC into the router, turned into nUSD in Synapse's pool, to Arbitrum.
        syn(
            225,
            Some((
                [0, 1],
                "17982328",
                "115792089237316195423570985008687907853269984665640564039457584007913129639935",
            )),
            "0x14d0447f49bf52f76138cbeb313c147cfa372a28",
            NUSD,
            19_970_416_321_383_245_289,
            42161,
        ),
        // USDT from an aggregator's contract into the router, the same, for another recipient.
        syn(
            270,
            Some(([0, 1], "1020305078", "1687217139")),
            "0x6542fdc2061210bb8814818bdaca7a61d458a32b",
            NUSD,
            10_188_985_836_714_123_512_227,
            42161,
        ),
        None,
    ]
}

/// Each record, and the receipt's moves the pairing reads (ADR-0032): for ether, the caller's
/// ether into a Synapse contract, that contract's ether into WETH9, WETH9's `Deposit`
/// crediting it (WETH from the WETH9 contract) and the bridge's pull of WETH from it.
#[tokio::test]
async fn synapse_deposits_from_receipts() {
    let al = api("bridges-synapse");
    let weth = eth(WETH);
    for (hash, expected) in SYNAPSE_TXS.iter().zip(synapse_deposits()) {
        let tx = al.tx(hash).await.unwrap();
        let read = tx.bridge_deposits.clone().unwrap();
        let Some(d) = expected else {
            assert!(read.is_empty(), "{hash}: {read:?}");
            continue;
        };
        assert_eq!(read, vec![d.clone()], "{hash}");
        let pulled: Vec<&Transfer> = tx
            .transfers
            .iter()
            .filter(|t| t.asset.contract == d.token && t.to == d.contract)
            .collect();
        assert_eq!(pulled.len(), 1, "{hash}: {pulled:?}");
        assert_eq!(pulled[0].amount.raw, d.amount, "{hash}");
        if d.token.as_ref() == Some(&weth) {
            let zap = &pulled[0].from;
            let k = d.amount;
            let has = |from: &Address, to: &Address, token: Option<&Address>| {
                tx.transfers.iter().any(|t| {
                    t.from == *from
                        && t.to == *to
                        && t.asset.contract.as_ref() == token
                        && t.amount.raw == k
                })
            };
            assert!(has(&tx.from, zap, None), "{hash}: the caller's ether");
            assert!(has(zap, &weth, None), "{hash}: the wrap's ether");
            assert!(has(&weth, zap, Some(&weth)), "{hash}: the wrap");
        }
    }
}

/// A record of Synapse's layout is kept only from a proxy that ran a checked implementation
/// before the block and after it: the bridge proxy did (its slot read at each), an address
/// that is no proxy (the zap: its slot is empty) did not.
#[tokio::test]
async fn synapse_records_need_a_checked_implementation() {
    let al = api("bridges-synapse");
    let tx = al.tx(SYNAPSE_TXS[3]).await.unwrap();
    let real = tx.bridge_deposits.unwrap().remove(0);
    let block = tx.block.as_ref().unwrap().height;
    assert_eq!(
        al.implementation(real.contract.as_str(), block)
            .await
            .unwrap(),
        Some("0x31fe393815822edacbd81c2262467402199efd0d".into())
    );
    let mut other = real.clone();
    other.contract = eth("0x6571d6be3d8460cf5f7d6711cd9961860029d85f");
    assert_eq!(
        al.implementation(other.contract.as_str(), block)
            .await
            .unwrap(),
        None
    );
    let kept = al
        .confirm_synapse(vec![real.clone(), other], block)
        .await
        .unwrap();
    assert_eq!(kept, vec![real]);
}

// ---- Wormhole (ADR-0033) ---------------------------------------------------------------

/// Deposits into Wormhole's token bridge (2026-12-09), one of each kind found, under each
/// family of its implementations: tokens of Ethereum's own (6, 8 and 18 decimals), ether
/// (whole Wormhole units; with a part below them sent back; with a relayer fee), WETH as a
/// token, Wormhole-wrapped tokens burned (one with a fee), transfers with payload (direct, and
/// through a relayer's contract), and one under the implementation not verified on Sourcify
/// (0xade0…), whose record is not read.
const WORMHOLE_TXS: [&str; 13] = [
    "0x487a0cf1f0ced5230ea7f97998a7aa164a337ce9d4d40789bdcf6601bffbed0f",
    "0xf8b5db2f48f51edd6b41856024ffb5911f2b937a8b0bebb98be4aa385aa69a11",
    "0x76366b10bf8aabe4f30519311dc906dcfc3a0702d12434aa3756b11698baaecb",
    "0xddacad0f2b153f3b9e42adabba82f77dbe78d5b936c7cb933f5c4fad93cbb8f9",
    "0xe7eab904e4cacc7884ed0b9271d039de1b27f1b11d74ce44f8923d94dbe7f1b0",
    "0x9ec8aaebfdc3d507a9ee47b39c6366967c18c16be09eb41ee9b3fa10c1757dac",
    "0xd40340bd4c0e04fefd2324a3d22ab795fa6803e292f191c28d8f3b8f1550b5bc",
    "0x64a6fe6f2911fc94cad9ae80e46dcce1b0557c15ad5407b07a0b621228ff05a5",
    "0x9979d59f16e750c1a98a0578f53e08d37e089aaad4b6c2ee268c170d87eec022",
    "0xd5bf82f4112147dcffeef9dcbbfc803b62ad4eae2bc113eef579dc58540cd482",
    "0xe364c6965340f13716dbea109c252a66e8cf8c64c6789ab16d742a64146487ca",
    "0xf1bb10ddd8677b885334360ce99e28c63cd1194c130aa48160f352f4a8af89f2",
    "0xa30fa42ea6121bcc84c70837c3b8cfc778b91ffec89df8e31224d04a4a8a443e",
];

/// What a Wormhole record in `WORMHOLE_TXS` says: its log, the caller it names (payload 3),
/// the recipient's 32-byte word, the token on Ethereum, the amount and fee scaled to base units,
/// Wormhole's chain id, the sequence, the record's own amount and fee in Wormhole's units, the
/// token's decimals, a wrapped token's home (chain, address) and a payload (length, keccak).
struct Wh {
    index: u32,
    depositor: Option<&'static str>,
    recipient: &'static str,
    token: &'static str,
    amount: u128,
    fee: Option<u128>,
    chain: u64,
    sequence: u64,
    units: (u128, u128),
    decimals: u8,
    origin: Option<(u16, &'static str)>,
    payload: Option<(u64, &'static str)>,
}

/// The records of `WORMHOLE_TXS`, as read on 2026-12-09 and checked against a separate
/// decoding of the same receipts (amounts, fees and chains in Wormhole's units).
fn wormhole_deposits() -> Vec<Option<BridgeDeposit>> {
    let expected = [
        Some(Wh {
            index: 22,
            depositor: None,
            recipient: "0x000000000000000000000000953c1ba7029c92741a1739dcd18a8a462109b618",
            token: "0xdac17f958d2ee523a2206206994597c13d831ec7",
            amount: 108379616,
            fee: None,
            chain: 13,
            sequence: 703502,
            units: (108379616, 0),
            decimals: 6,
            origin: None,
            payload: None,
        }),
        Some(Wh {
            index: 475,
            depositor: None,
            recipient: "0x0bb313b5628e21500edbbbc5015365fd573dd3f5aee3d1919fc44a625d99e962",
            token: "0x92d6c1e31e14520e676a687f0a93788b716beff5",
            amount: 1985971319860000000000,
            fee: None,
            chain: 1,
            sequence: 703759,
            units: (198597131986, 0),
            decimals: 18,
            origin: None,
            payload: None,
        }),
        Some(Wh {
            index: 194,
            depositor: None,
            recipient: "0x26bd300df70657d40e14ee0e586bbd379644a71552b3881e8d8b557f742ec7ee",
            token: "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2",
            amount: 5000000000000000000,
            fee: None,
            chain: 1,
            sequence: 711042,
            units: (500000000, 0),
            decimals: 18,
            origin: None,
            payload: None,
        }),
        Some(Wh {
            index: 126,
            depositor: None,
            recipient: "0xd28c4d23b4de5cb20bba7fd76277e5804ea767cb41e806e132d8beb8112cc4ca",
            token: "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2",
            amount: 59709310000000000,
            fee: None,
            chain: 22,
            sequence: 591432,
            units: (5970931, 0),
            decimals: 18,
            origin: None,
            payload: None,
        }),
        Some(Wh {
            index: 184,
            depositor: None,
            recipient: "0x000000000000000000000000692b8c626e05cd5da5e2a2f3f4ab7cbce45411aa",
            token: "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2",
            amount: 120000000000000000,
            fee: Some(444930000000000),
            chain: 5,
            sequence: 71095,
            units: (12044493, 44493),
            decimals: 18,
            origin: None,
            payload: None,
        }),
        Some(Wh {
            index: 465,
            depositor: None,
            recipient: "0x7d32281dff1843b9ad34d59068b3d394d98fd4a3213b2e8abb8ce70188b6b455",
            token: "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2",
            amount: 7800000000000000000,
            fee: None,
            chain: 1,
            sequence: 711574,
            units: (780000000, 0),
            decimals: 18,
            origin: None,
            payload: None,
        }),
        Some(Wh {
            index: 1280,
            depositor: None,
            recipient: "0x000000000000000000000000d847a66addd9995116e64ba2430551d60568eea6",
            token: "0x85f138bfee4ef8e540890cfb48f620571d67eda3",
            amount: 830000000000000000000,
            fee: None,
            chain: 6,
            sequence: 703700,
            units: (83000000000, 0),
            decimals: 18,
            origin: Some((
                6,
                "0x000000000000000000000000b31f66aa3c1e785363f0875a1b74e27b85fd66c7",
            )),
            payload: None,
        }),
        Some(Wh {
            index: 720,
            depositor: None,
            recipient: "0x7d671e7edb3f496f688f297c3f2e371c5ef677e1a5568ec943893c2bf99ee289",
            token: "0xd31a59c85ae9d8edefec411d448f90841571b89c",
            amount: 3350000000,
            fee: Some(55991040),
            chain: 1,
            sequence: 78871,
            units: (340599104, 5599104),
            decimals: 9,
            origin: Some((
                1,
                "0x069b8857feab8184fb687f634618c035dac439dc1aeb3b5598a0f00000000001",
            )),
            payload: None,
        }),
        Some(Wh {
            index: 68,
            depositor: Some("0x4ac9d2161d3336c15812aab19ed33c971ad76a51"),
            recipient: "0x08edddf3b5695d3b36c1a42b74b8d9b744ff1016977b2235d52ab8b35c94f420",
            token: "0x6de037ef9ad2725eb40118bb1702ebb27e4aeb24",
            amount: 111910000000000000000,
            fee: None,
            chain: 1,
            sequence: 703760,
            units: (11191000000, 0),
            decimals: 18,
            origin: None,
            payload: Some((
                33,
                "0xa0a8e06eed80465606b438951cfda82fe728d848c526d640ff8868e5f65c2567",
            )),
        }),
        Some(Wh {
            index: 548,
            depositor: Some("0xa8969f3f8d97b3ed89d4e2ec19b6b0cfd504b212"),
            recipient: "0x0000000000000000000000002513515340ff71dd5af02fc1bdb9615704d91524",
            token: "0x249130f5e2dd4cf278180c0df8273f3592ad1247",
            amount: 10000234644,
            fee: None,
            chain: 4,
            sequence: 703701,
            units: (10000234644, 0),
            decimals: 0,
            origin: None,
            payload: Some((
                32,
                "0x194e920b8aa8a394217f6739180c32fc60bb1864c40d6f2aa26432265df08daf",
            )),
        }),
        Some(Wh {
            index: 575,
            depositor: None,
            recipient: "0x349512acbca90075669860a36654d24dff9b18770aa49fc6bcabf6cc543a1f13",
            token: "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48",
            amount: 3000000000,
            fee: None,
            chain: 1,
            sequence: 4318,
            units: (3000000000, 0),
            decimals: 6,
            origin: None,
            payload: None,
        }),
        Some(Wh {
            index: 216,
            depositor: None,
            recipient: "0xa51d3cad15aba5ea235383423a2976973e9abeb43b7c93dae2d7a0be2d3ab8c8",
            token: "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48",
            amount: 2000000000,
            fee: Some(1992032),
            chain: 1,
            sequence: 71099,
            units: (2001992032, 1992032),
            decimals: 6,
            origin: None,
            payload: None,
        }),
        None,
    ];
    expected
        .into_iter()
        .map(|w| {
            let w = w?;
            Some(BridgeDeposit {
                index: w.index,
                protocol: if w.payload.is_some() {
                    BridgeProtocol::WormholeWithPayload
                } else {
                    BridgeProtocol::Wormhole
                },
                contract: eth("0x3ee18b2214aff97000d974cf647e7c347e8fa585"),
                relay: Some(eth("0x98f3c9e6e3face36baad05fe09d375ef1464288b")),
                depositor: w.depositor.map(eth),
                recipient: w.recipient.into(),
                token: Some(eth(w.token)),
                remote_token: None,
                amount: w.amount,
                fee: DepositFee {
                    stated: w.fee,
                    ..DepositFee::default()
                },
                arrival: None,
                withdrawal: None,
                to_chain: Some(ToChain {
                    id: w.chain,
                    contract: None,
                    numbering: ChainNumbering::Wormhole,
                }),
                swap: None,
                wormhole: Some(WormholeMessage {
                    sequence: w.sequence,
                    amount: w.units.0,
                    fee: w.units.1,
                    decimals: w.decimals,
                    origin: w.origin.map(|(chain, address)| WormholeOrigin {
                        chain,
                        address: address.into(),
                    }),
                    payload: w.payload.map(|(len, keccak)| WormholePayload {
                        len,
                        keccak: keccak.into(),
                    }),
                    // The core's fee has been 0 at every block sampled (ADR-0033).
                    message_fee: Some(0),
                }),
            })
        })
        .collect()
}

/// Each record, and the receipt's moves the pairing reads (ADR-0033): a token's single pull
/// into the token bridge of the record's amount with its fee (a wrapped token's then burned);
/// for ether, the call's value into the bridge, any part below Wormhole's units sent back to
/// the caller, and the rest wrapped (WETH9's `Deposit` crediting the bridge).
#[tokio::test]
async fn wormhole_deposits_from_receipts() {
    let al = api("bridges-wormhole");
    let bridge = eth("0x3ee18b2214aff97000d974cf647e7c347e8fa585");
    let weth = eth(WETH);
    for (hash, expected) in WORMHOLE_TXS.iter().zip(wormhole_deposits()) {
        let tx = al.tx(hash).await.unwrap();
        let read = tx.bridge_deposits.clone().unwrap();
        let Some(d) = expected else {
            assert!(read.is_empty(), "{hash}: {read:?}");
            continue;
        };
        assert_eq!(read, vec![d.clone()], "{hash}");
        let taken = d.amount + d.fee.stated.unwrap_or(0);
        let into: Vec<&Transfer> = tx
            .transfers
            .iter()
            .filter(|t| t.asset.contract == d.token && t.to == bridge)
            .collect();
        assert_eq!(into.len(), 1, "{hash}: {into:?}");
        assert_eq!(into[0].amount.raw, taken, "{hash}");
        let ether_in: Vec<&Transfer> = tx
            .transfers
            .iter()
            .filter(|t| t.asset.contract.is_none() && t.to == bridge)
            .collect();
        if d.token.as_ref() == Some(&weth) && into[0].from == weth {
            // Wrapped by the bridge: the call's ether in, the part below 10^10 wei back.
            assert_eq!(ether_in.len(), 1, "{hash}");
            let back: u128 = tx
                .transfers
                .iter()
                .filter(|t| {
                    t.asset.contract.is_none() && t.from == bridge && t.to == ether_in[0].from
                })
                .map(|t| t.amount.raw)
                .sum();
            assert!(back < 10u128.pow(10), "{hash}");
            assert_eq!(ether_in[0].amount.raw, taken + back, "{hash}");
        }
        if d.wormhole.as_ref().unwrap().origin.is_some() {
            assert!(
                tx.transfers.iter().any(|t| t.asset.contract == d.token
                    && t.from == bridge
                    && t.to.as_str() == "0x0000000000000000000000000000000000000000"
                    && t.amount.raw == taken),
                "{hash}: the burn"
            );
        }
    }
}

/// Wormhole's records are read only where both proxies ran a checked implementation: the
/// last transaction is from the weeks the token bridge ran 0xade0…, whose source is not on
/// Sourcify (read before the block: no further read is needed).
#[tokio::test]
async fn wormhole_records_need_checked_implementations() {
    let al = api("bridges-wormhole");
    let tx = al.tx(WORMHOLE_TXS[12]).await.unwrap();
    let block = tx.block.as_ref().unwrap().height;
    assert_eq!(
        al.implementation("0x3ee18b2214aff97000d974cf647e7c347e8fa585", block - 1)
            .await
            .unwrap(),
        Some("0xade06bc75dc1fc3fb7442e0cfb8ca544b23af789".into())
    );
    assert!(tx.bridge_deposits.unwrap().is_empty());
}

// ---- rollups (ADR-0026) ----------------------------------------------------------------

/// The reader of `net` on the saved answers of `set`.
fn rollup_api(net: Network, set: &str) -> Alchemy {
    let f = Arc::new(Fixtures::new("alchemy", set));
    let a = Alchemy::with_transport(
        net.alchemy_host,
        net.alchemy_url(),
        key_source(Some(test_key())),
        f,
    )
    .network(net);
    if recording() { a } else { a.unpaced() }
}

/// A Base account that brings ether from Ethereum through the portal to itself (OP Stack
/// deposits: a mint, then a transfer to itself), and spends it (2026-12-08).
const BASE_DEPOSITOR: &str = "0x25fae81c1808d6db9a2c3377da110c85e4a04999";
/// Its first deposit transaction on Base: 0.008 ether minted to it, sent to itself.
const BASE_DEPOSIT: &str = "0xfbe604d8b2a2b796ce0a8ec1d1490bd31ffff3ee571159209a25d6ed70a96656";
/// An OP Mainnet account whose ether came mostly through contracts (the L1 standard bridge,
/// DEX payouts), which Alchemy does not list on OP Mainnet.
const OP_ACCOUNT: &str = "0xdc72cbcb44dcbeca444d4db1d7f4d9e47cdd188e";
/// One of its transactions on OP Mainnet: a plain ether payment with an L1 data fee.
const OP_PAYMENT: &str = "0x31060aae302840cba4f3bdd81d0c2334f17d4001f375a06d24df8cb9dc370955";
/// An Arbitrum One ether deposit (type 0x64) from the delayed inbox: 46.29 ether to
/// 0x4f00…bbdb, the Ethereum deposit 0x6ee7309d… of `BRIDGE_DEPOSITS`.
const ARB_DEPOSIT: &str = "0xee58e3272c4d48dfddce05cdeb52ec494c610dac36abc1456562435d6726da1e";

fn on(chain: Chain, a: &str) -> Address {
    Address::parse(chain, a).unwrap()
}

#[tokio::test]
async fn op_stack_deposits_credit_their_sender_and_the_balance_agrees() {
    let al = rollup_api(network::BASE, "base-deposits");
    let me = on(Chain::Base, BASE_DEPOSITOR);
    let pages = all_pages(&al, &me, None).await;
    assert!(pages.iter().all(|p| p.unlisted.is_empty()), "{pages:?}");
    let all = joined(pages);
    let zero = on(Chain::Base, ZERO_ADDRESS);
    let first: Vec<&Transfer> = all
        .transfers
        .iter()
        .filter(|t| t.tx_hash == BASE_DEPOSIT)
        .collect();
    // The mint (0, from the zero address), then the deposit's own transfer to itself (1).
    assert_eq!(first.len(), 2, "{first:?}");
    assert_eq!(
        (
            first[0].index,
            &first[0].from,
            &first[0].to,
            first[0].amount.raw
        ),
        (0, &zero, &me, 8_000_000_000_000_000)
    );
    assert_eq!(first[0].kind, TransferKind::Internal);
    assert_eq!(
        (first[1].index, &first[1].from, &first[1].to),
        (1, &me, &me)
    );
    assert!(all.transfers.iter().all(|t| t.asset.chain == Chain::Base));
    // Deposits pay no fee.
    assert!(all.fees.iter().all(|f| f.tx_hash != BASE_DEPOSIT));
    // The transaction reader numbers them alike.
    let tx = al.tx(BASE_DEPOSIT).await.unwrap();
    assert_eq!(tx.fee, 0);
    assert!(!tx.internal_unlisted);
    // No withdrawal in it (ADR-0027: read on the rollups).
    assert_eq!(tx.bridge_deposits, Some(Vec::new()));
    let read: Vec<(u32, &Address, u128)> = tx
        .transfers
        .iter()
        .map(|t| (t.index, &t.from, t.amount.raw))
        .collect();
    assert_eq!(
        read,
        vec![
            (0, &zero, 8_000_000_000_000_000),
            (1, &me, 8_000_000_000_000_000)
        ]
    );
}

#[tokio::test]
async fn ether_a_rollup_does_not_list_is_reported_from_the_balance() {
    let al = rollup_api(network::OPTIMISM, "op-unlisted");
    let me = on(Chain::Optimism, OP_ACCOUNT);
    let pages = all_pages(&al, &me, None).await;
    let unlisted: Vec<&ct_core::UnlistedNative> =
        pages.iter().flat_map(|p| p.unlisted.iter()).collect();
    // Ether through the L1 standard bridge and DEX payouts arrived unlisted.
    assert!(!unlisted.is_empty());
    assert!(unlisted.iter().all(|u| u.inflow), "{unlisted:?}");
    let all = joined(pages);
    assert!(
        all.transfers.iter().all(|t| t.kind == TransferKind::Native),
        "only listed transactions' own transfers"
    );
    // Fees include the L1 data fee.
    let fee = all.fees.iter().find(|f| f.tx_hash == OP_PAYMENT).unwrap();
    assert_eq!(fee.amount, 21_000 * 0x18815 + 0x001d_b484_defe);
    let tx = al.tx(OP_PAYMENT).await.unwrap();
    assert_eq!(tx.fee, fee.amount);
    assert!(tx.internal_unlisted);
    // WETH histories cannot be complete there.
    let weth = on(Chain::Optimism, network::OP_STACK_WETH);
    assert!(matches!(
        al.history(&me, Some(&weth), None).await,
        Err(ProviderError::Unsupported(_))
    ));
}

#[tokio::test]
async fn an_arbitrum_ether_deposit_is_a_transfer_without_fee() {
    let al = rollup_api(network::ARBITRUM, "arb-deposit");
    let tx = al.tx(ARB_DEPOSIT).await.unwrap();
    assert_eq!(tx.chain, Chain::Arbitrum);
    assert_eq!(tx.fee, 0);
    assert!(tx.success && tx.internal_unlisted);
    let t = &tx.transfers[..];
    assert_eq!(t.len(), 1);
    assert_eq!(
        (
            t[0].index,
            t[0].from.as_str(),
            t[0].to.as_str(),
            t[0].amount.raw
        ),
        (
            0,
            "0x60115478cc52b5f7c07502867d3c1c3ef808ccec",
            "0x4f005478cc52b5f7c07502867d3c1c3ef808bbdb",
            46_290_803_879_705_747_747
        )
    );
    // The recipient's history: the deposit listed, the balance in agreement.
    let me = on(
        Chain::Arbitrum,
        "0x4f005478cc52b5f7c07502867d3c1c3ef808bbdb",
    );
    let pages = all_pages(&al, &me, None).await;
    assert!(pages.iter().all(|p| p.unlisted.is_empty()), "{pages:?}");
    assert!(
        joined(pages)
            .transfers
            .iter()
            .any(|x| x.tx_hash == ARB_DEPOSIT && x.amount.raw == t[0].amount.raw)
    );
}

// ---- bridge arrivals (ADR-0026) -----------------------------------------------------------

/// The deposit `BRIDGE_DEPOSITS` records for `hash`, as the Ethereum reader decodes it.
async fn deposit_of(hash: &str) -> BridgeDeposit {
    let tx = api("bridges").tx(hash).await.unwrap();
    tx.bridge_deposits.unwrap().remove(0)
}

#[tokio::test]
async fn deposits_derive_the_transaction_they_create_on_the_rollup() {
    // Derived from the receipts alone; each found on its chain with the deposit's sender,
    // recipient and amount (checked live on 2026-12-08, and by the arrival tests below).
    let expected = [
        (
            "0x1663b720bfc6f4ea87c68b69c4b6e899ebfb586a9ff91126fe69283b6359cddd",
            Some((
                Chain::Optimism,
                "0x885d322e7504a1fc4e6d0d7ca3817292b426f27f356bc270a857a451ffdb2afe",
            )),
        ),
        (
            "0x274dd9d7e37dd2954df57f2a3ddf7a5f124f28ab5369cdc53367afb30c252095",
            Some((
                Chain::Optimism,
                "0xae6a1bb21bc504e2ebe1a1e33190f2f5af2aa6a1edb75a37cabfd8849abc8d98",
            )),
        ),
        (
            "0x97650793dc509a9049061aaaf2fcb7133a8f12007cad2011f6f1d00bb9462fd2",
            Some((
                Chain::Base,
                "0xba1678aa23ad3456164ef284cfcd8558b76544949e94895e2533649f50f2da41",
            )),
        ),
        // The Arbitrum ether deposit's transaction there is `ARB_DEPOSIT`.
        (
            "0x6ee7309de9a4a500abaf63fde963c23362ab6bc8f419776e4c0f4d3d48e78ec1",
            Some((Chain::Arbitrum, ARB_DEPOSIT)),
        ),
        // Arbitrum token deposits (retryable tickets) and Polygon PoS: not derived.
        (
            "0x251b89116ae0b27d984118dd9d5b5510db8cb7ade80c9bf8576e95d57b008cb4",
            None,
        ),
        (
            "0x6774b5269eea0e011770f766d5289e5c4945ab971db3f5c85611f6fced57eb91",
            None,
        ),
    ];
    for (hash, want) in expected {
        let d = deposit_of(hash).await;
        assert_eq!(
            d.arrival.map(|r| (r.chain, r.tx_hash)),
            want.map(|(c, h)| (c, h.to_string())),
            "{hash}"
        );
    }
}

#[tokio::test]
async fn arrivals_are_read_on_the_rollup() {
    use ct_core::ArrivalOutcome;
    // Ether through OP Mainnet's standard bridge: the L2 bridge's event records the payment.
    let d = deposit_of("0x1663b720bfc6f4ea87c68b69c4b6e899ebfb586a9ff91126fe69283b6359cddd").await;
    let op = rollup_api(network::OPTIMISM, "op-arrival");
    let ArrivalOutcome::Arrived(a) = op.arrival(&d).await.unwrap() else {
        panic!("not arrived")
    };
    assert_eq!(
        (a.chain, a.recipient.as_str(), a.amount, a.event_index),
        (Chain::Optimism, OP_ACCOUNT, 6_700_000_000_000_000, Some(1))
    );
    assert_eq!(a.asset, Asset::native(Chain::Optimism));
    // The transaction there shows the bridge's payment, though internal transfers are not
    // listed on OP Mainnet.
    let tx = op.tx(&a.tx_hash).await.unwrap();
    let paid: Vec<(&str, &str, u128)> = tx
        .transfers
        .iter()
        .filter(|t| t.kind == TransferKind::Internal)
        .map(|t| (t.from.as_str(), t.to.as_str(), t.amount.raw))
        .collect();
    assert!(paid.contains(&(
        "0x4200000000000000000000000000000000000010",
        OP_ACCOUNT,
        6_700_000_000_000_000
    )));

    // USDT through the same bridge, to another recipient: the token there.
    let d = deposit_of("0x274dd9d7e37dd2954df57f2a3ddf7a5f124f28ab5369cdc53367afb30c252095").await;
    let o = op.arrival(&d).await.unwrap();
    let ArrivalOutcome::Arrived(a) = o else {
        panic!("{o:?}")
    };
    assert_eq!(
        a.asset.contract.as_ref().map(|c| c.as_str()),
        Some("0x94b008aa00579c1307b0ef2c499ad98a8ce58e58")
    );
    assert_eq!(
        (a.recipient.as_str(), a.amount),
        ("0x3a6a724595184dda4be69db1ce726f2ac3d66b87", 6_000_000_000)
    );

    // Ether at Base's portal: the transaction itself pays the recipient.
    let d = deposit_of("0x97650793dc509a9049061aaaf2fcb7133a8f12007cad2011f6f1d00bb9462fd2").await;
    let base = rollup_api(network::BASE, "base-arrival");
    let ArrivalOutcome::Arrived(a) = base.arrival(&d).await.unwrap() else {
        panic!("not arrived")
    };
    assert_eq!((a.event_index, a.amount), (None, 500_000_000_000_000));

    // Arbitrum ether at the inbox.
    let d = deposit_of("0x6ee7309de9a4a500abaf63fde963c23362ab6bc8f419776e4c0f4d3d48e78ec1").await;
    let arb = rollup_api(network::ARBITRUM, "arb-arrival");
    let ArrivalOutcome::Arrived(a) = arb.arrival(&d).await.unwrap() else {
        panic!("not arrived")
    };
    assert_eq!(a.tx_hash, ARB_DEPOSIT);

    // A token deposit through Arbitrum's gateway: not derived, said so.
    let d = deposit_of("0x251b89116ae0b27d984118dd9d5b5510db8cb7ade80c9bf8576e95d57b008cb4").await;
    let ArrivalOutcome::Unknown { reason } = arb.arrival(&d).await.unwrap() else {
        panic!("derived")
    };
    assert!(reason.contains("retryable ticket"), "{reason}");
}

// ---- withdrawals to Ethereum (ADR-0027) -----------------------------------------------------

/// Ether withdrawals read on the rollups: (chain, transaction, log index, protocol, contract,
/// relay, sender, recipient, wei, Ethereum contract, id). Ids as the events name them
/// (`MessagePassed`'s withdrawal hash, `L2ToL1Tx`'s position), read with a separate script
/// on 2026-12-08.
type Withdrawal<'a> = (
    Chain,
    &'a str,
    u32,
    BridgeProtocol,
    &'a str,
    Option<&'a str>,
    &'a str,
    &'a str,
    u128,
    &'a str,
    &'a str,
);
const OP_BRIDGE_WITHDRAWAL: &str =
    "0x34c7e0a3363c79220e0683d651e091ea096fc80856b0e3f65ac8f61d83fdc05a";
const WITHDRAWALS: [Withdrawal; 5] = [
    // OP Mainnet: 64.37 ether through the L2 standard bridge (`withdraw`), to the sender.
    (
        Chain::Optimism,
        OP_BRIDGE_WITHDRAWAL,
        49,
        BridgeProtocol::OpStack,
        "0x4200000000000000000000000000000000000010",
        Some("0x4200000000000000000000000000000000000016"),
        "0x11fc92f8f1777fbe407eef51b8807f8540528568",
        "0x11fc92f8f1777fbe407eef51b8807f8540528568",
        64_372_468_703_371_777_392,
        "0xbeb5fc579115071764c7423a4f12edde41f106ed",
        "0xc6059cb1da4d3e376566e4830c43d21b24136615da7032fadd4b199cdda9331e",
    ),
    // OP Mainnet: 1.0997 ether sent straight to the message passer.
    (
        Chain::Optimism,
        "0x0d59914ae9edd64aca2799d467c069520ae9cf0fb0ff88fe15aeef1a2740bf44",
        0,
        BridgeProtocol::OpStack,
        "0x4200000000000000000000000000000000000016",
        None,
        "0x832f1ff1fe40efd3df1a34d0fd250f38a9b2d3ed",
        "0x832f1ff1fe40efd3df1a34d0fd250f38a9b2d3ed",
        1_099_700_000_000_000_000,
        "0xbeb5fc579115071764c7423a4f12edde41f106ed",
        "0xb16731c82db6a8993a9e5fed536b6cd3f5e7b0b79d22950f01127a9fea866bb0",
    ),
    // Base: 0.05 ether through the L2 standard bridge.
    (
        Chain::Base,
        "0x854381c021ae16f0a19fd7bfe0b6eb834122494af9144c9092af8d81fdc9fe78",
        12,
        BridgeProtocol::OpStack,
        "0x4200000000000000000000000000000000000010",
        Some("0x4200000000000000000000000000000000000016"),
        "0xced3420927c3febe1d7dcc7374f236d7c9ebc03e",
        "0xced3420927c3febe1d7dcc7374f236d7c9ebc03e",
        50_000_000_000_000_000,
        "0x49048044d57e1c92a77f79988d21fa8faf74e97e",
        "0xb6078e1d4a3fe3b79c9682be5499108947979887ad4a5d8f35c7bced5936956a",
    ),
    // Base: 0.0094 ether straight to the message passer.
    (
        Chain::Base,
        "0x69568dc60d5b4472fc1c609d20a7d4ca342fbc23f71c5397c16614e89607f83a",
        55,
        BridgeProtocol::OpStack,
        "0x4200000000000000000000000000000000000016",
        None,
        "0x0705c6fa357939e6a948de9bf23c2ce0152f2383",
        "0x0705c6fa357939e6a948de9bf23c2ce0152f2383",
        9_400_000_000_000_000,
        "0x49048044d57e1c92a77f79988d21fa8faf74e97e",
        "0xc0c2b079fc6305ef990ebcbd3746d6aea46064b93944d2be62d7cb3022d696e5",
    ),
    // Arbitrum One: 16.0 ether through ArbSys (`withdrawEth`), to the sender.
    (
        Chain::Arbitrum,
        "0xce69623890f8f605395af6c8ec575b4fc75c508296620d22d58622bee67fc7f7",
        2,
        BridgeProtocol::Arbitrum,
        "0x0000000000000000000000000000000000000064",
        None,
        "0x3423bfffcdac347ecf2d0375cbe101bb762ccf8c",
        "0x3423bfffcdac347ecf2d0375cbe101bb762ccf8c",
        16_004_816_846_942_919_337,
        "0x0b9857ae2d4a3dbe74ffe1d7df045bb7f96e4840",
        "0x0000000000000000000000000000000000000000000000000000000000028ad2",
    ),
];

fn rollup_net(chain: Chain) -> Network {
    match chain {
        Chain::Arbitrum => network::ARBITRUM,
        Chain::Optimism => network::OPTIMISM,
        _ => network::BASE,
    }
}

/// The withdrawal `WITHDRAWALS` records for `hash` on `chain`, as the rollup's reader
/// decodes it.
async fn withdrawal_of(chain: Chain, hash: &str) -> BridgeDeposit {
    let tx = rollup_api(rollup_net(chain), "withdrawals")
        .tx(hash)
        .await
        .unwrap();
    tx.bridge_deposits.unwrap().remove(0)
}

#[tokio::test]
async fn rollup_withdrawals_from_receipts() {
    for (chain, hash, index, protocol, contract, relay, sender, recipient, amount, at, id) in
        WITHDRAWALS
    {
        let tx = rollup_api(rollup_net(chain), "withdrawals")
            .tx(hash)
            .await
            .unwrap();
        let w = tx.bridge_deposits.unwrap();
        assert_eq!(w.len(), 1, "{hash}: {w:?}");
        let w = &w[0];
        assert_eq!(
            (
                w.index,
                w.protocol,
                w.contract.as_str(),
                w.relay.as_ref().map(|r| r.as_str()),
                w.depositor.as_ref().map(|a| a.as_str()),
                w.recipient.as_str(),
                w.token.as_ref(),
                w.amount,
                w.arrival.as_ref(),
            ),
            (
                index,
                protocol,
                contract,
                relay,
                Some(sender),
                recipient,
                None,
                amount,
                None
            ),
            "{hash}"
        );
        let r = w.withdrawal.as_ref().unwrap();
        assert_eq!(
            (r.chain, r.contract.as_str(), r.id.as_str()),
            (Chain::Ethereum, at, id),
            "{hash}"
        );
        // Through the bridge, the message Ethereum's messenger relays it under.
        assert_eq!(r.message.is_some(), relay.is_some(), "{hash}");
    }
    // The hash under which Ethereum's messenger relayed the OP Mainnet bridge withdrawal
    // (its `RelayedMessage` in transaction 0x0dff5265…, block 26,044,465).
    let w = withdrawal_of(Chain::Optimism, OP_BRIDGE_WITHDRAWAL).await;
    assert_eq!(
        w.withdrawal.unwrap().message.as_deref(),
        Some("0x0330865e2e917fea29931fe832804f7042e5d16ff8459d12c4dd8561beda4543")
    );
}

#[tokio::test]
async fn withdrawals_are_found_where_ethereum_finalized_them() {
    let eth = api("finalizations");
    let mut found = Vec::new();
    for (chain, hash, ..) in WITHDRAWALS {
        let d = withdrawal_of(chain, hash).await;
        let o = eth.finalization(&d).await.unwrap();
        let ct_core::ArrivalOutcome::Arrived(a) = o else {
            panic!("{hash}: {o:?}")
        };
        assert_eq!(
            (
                a.chain,
                a.recipient.as_str(),
                a.amount,
                a.asset.contract.as_ref()
            ),
            (Chain::Ethereum, d.recipient.as_str(), d.amount, None),
            "{hash}"
        );
        found.push((a.tx_hash, a.block_height, a.event_index));
    }
    // Each finalization and the event that pays the recipient there, read with a separate
    // script on 2026-12-08 (the OP Mainnet bridge withdrawal: the L1 standard bridge's
    // `ETHBridgeFinalized` after the messenger's `RelayedMessage` of its message; straight
    // withdrawals: the portal's `WithdrawalFinalized`; Arbitrum: the bridge's
    // `BridgeCallTriggered`).
    let expected = [
        (
            "0x0dff5265a8c5fc0be1a09bfbc29b010a1a4e46778e4b0c26b45a3f0c9c23d9b3",
            26_044_465,
            53,
        ),
        (
            "0xb238821df4959d582b81f87235be65b6b2c8402da95f09c5fca507fd0018a134",
            26_351_389,
            486,
        ),
        (
            "0x80d17dcc6e2c8fd1824fc8f02e8340059b3260fd410bafb7096bfa27f6377eb5",
            26_573_994,
            1580,
        ),
        (
            "0xffbbfdca6ab2398d1c9855731072c9efa1383c36fb4562eea9c51b6904764cd4",
            26_266_518,
            468,
        ),
        (
            "0xf823dd7bfbcc2d9f80a263fb1b1af6a93cfb8a995919145348607dac7a613cd8",
            26_168_484,
            186,
        ),
    ];
    for (f, (hash, block, index)) in found.iter().zip(expected) {
        assert_eq!(*f, (hash.to_string(), block, Some(index)));
    }

    // A Base withdrawal of 5,000 ether through the bridge that was never finalized.
    let tx = rollup_api(network::BASE, "withdrawals")
        .tx("0x81d9b12eace5c539e847a933c1ed279704bf9765c4f69025294037c352d8f3d4")
        .await
        .unwrap();
    let d = tx.bridge_deposits.unwrap().remove(0);
    assert_eq!(d.amount, 5_000_000_000_000_000_000_000);
    let ct_core::ArrivalOutcome::Unknown { reason } = eth.finalization(&d).await.unwrap() else {
        panic!("finalized")
    };
    assert!(reason.contains("not finalized on Ethereum"), "{reason}");
}

/// A wallet whose WETH transfer in block 26,022,196 Alchemy lists twice: log 831 (in the
/// receipt) and log 1526, a copy from the block of the 00:05:23 slot that the network replaced
/// with the block of the 00:05:35 slot (ADR-0029). The transaction's own row carries the
/// replaced block's time too.
const REPLACED_HOLDER: &str = "0x092de8b45b1fa8715bef661220b9ad16434da111";
const REPLACED_TX: &str = "0xb508eade45042a6f34124c910a4ecc45536fab14e0333506a94dab1368ee434f";
const REPLACED_BLOCK: u64 = 26_022_196;
/// The block's time (00:05:35 UTC), and the replaced block's (00:05:23).
const BLOCK_TIME: u64 = 1_789_949_135;
const STALE_TIME: u64 = 1_789_949_123;
/// The WETH it received in that transaction.
const REPLACED_WETH: u128 = 0x24a7_1f3c_612b_65f6;

#[tokio::test]
async fn copies_from_a_replaced_block_are_settled_from_the_chain() {
    let al = api("replaced");
    let me = eth(REPLACED_HOLDER);
    let b = REPLACED_BLOCK;
    let of_tx = |rows: &[Row]| {
        let mut v: Vec<_> = rows
            .iter()
            .filter(|r| r.hash == REPLACED_TX)
            .map(|r| (r.log_index, r.time))
            .collect();
        v.sort();
        v
    };
    // The WETH transfer as listed: twice, the copy with the replaced block's time.
    let received = json!({"category": ["erc20"], "contractAddresses": [WETH],
                          "excludeZeroValue": true, "toAddress": REPLACED_HOLDER});
    let (rows, _) = al
        .list(&received, Dir::Asc, Some(b), Some(b), b, PAGE_ROWS)
        .await
        .unwrap();
    assert_eq!(
        of_tx(&rows),
        vec![(Some(831), BLOCK_TIME), (Some(1526), STALE_TIME)]
    );
    // Two times for one transaction: the block is read. The receipt has log 831 only.
    assert_eq!(
        replaced::suspect_blocks(&rows, &HashMap::new()),
        BTreeSet::from([b])
    );
    let settled = al.settle(rows, &me, &mut HashMap::new()).await.unwrap();
    assert_eq!(of_tx(&settled), vec![(Some(831), BLOCK_TIME)]);

    // Its own row, alone, contradicts no other row...
    let sent = json!({"category": ["external"], "excludeZeroValue": false,
                      "fromAddress": REPLACED_HOLDER});
    let (rows, _) = al
        .list(&sent, Dir::Asc, Some(b), Some(b), b, PAGE_ROWS)
        .await
        .unwrap();
    assert_eq!(of_tx(&rows), vec![(None, STALE_TIME)]);
    assert!(replaced::suspect_blocks(&rows, &HashMap::new()).is_empty());
    // ...but its receipt does: its logs carry the block's time. It stays, with that time.
    let mut receipts = al
        .receipts(&BTreeSet::from([REPLACED_TX.to_string()]))
        .await
        .unwrap();
    assert_eq!(
        replaced::suspect_blocks(&rows, &receipts),
        BTreeSet::from([b])
    );
    let settled = al.settle(rows.clone(), &me, &mut receipts).await.unwrap();
    assert_eq!(of_tx(&settled), vec![(None, BLOCK_TIME)]);
    assert_eq!(settled.len(), rows.len());
    // A copy of an internal transfer is not settled: what calls moved is in no receipt.
    let mut internal = rows.clone();
    for r in &mut internal {
        r.cat = Cat::Internal;
    }
    let e = al.settle(internal, &me, &mut receipts).await.unwrap_err();
    assert!(e.to_string().contains("not known"), "{e}");
    // A row, in a block read, of a transaction the block does not hold: where it went is not
    // listed.
    let mut moved = rows.clone();
    let mut other = rows[0].clone();
    other.hash = SWAP.into();
    moved.push(other);
    let e = al.settle(moved, &me, &mut receipts).await.unwrap_err();
    assert!(e.to_string().contains("does not hold it"), "{e}");

    // A WETH page from the block lists the transfer once, at the block's time.
    let page = al.weth_page(&me, &eth(WETH), Some(b)).await.unwrap();
    let t: Vec<_> = page
        .transfers
        .iter()
        .filter(|t| t.tx_hash == REPLACED_TX)
        .map(|t| (t.index, t.time, t.amount.raw))
        .collect();
    assert_eq!(t, vec![(831, BLOCK_TIME, REPLACED_WETH)]);
}
