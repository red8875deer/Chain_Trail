//! mainnet.infura.io as the second source for Ethereum traces read from Alchemy (ADR-0023):
//! an archive node without traces. Transactions read by the app's Alchemy reader, checked
//! against Infura's own transaction, receipt and block; internal transfers by balance;
//! native histories by balance and nonce at the window's ends; token histories by
//! `eth_getLogs` within the window, or by token balance when the window is too wide. Real
//! answers saved; Infura's key (in its URL) replaced by `<key>`, Alchemy's (in a header)
//! never saved.
//!
//! Record missing answers once with real keys (one test at a time):
//! `CT_RECORD_FIXTURES=1 CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo test -p ct-verify --test infura_verify -- --test-threads=1`

use ct_core::{Address, Chain, TransferKind};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::{EthRpc, INFURA_API};
use ct_verify::account::{FactSource, Span, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::{Fixtures, INFURA_TEST_KEY, Redacted, env_or, read_by_alchemy};

/// A 1inch swap of 2024: tokens in, ether back through internal transfers, a WETH unwrap.
const SWAP: &str = "0x887547b537acbd6406323ee35d9ce953e9c3d8825713d5f8f491a82d85414bbf";
const SWAP_BLOCK: u64 = 20_794_024;
/// A 2020 transaction whose logs Blockscout lacked (block 10,081,906; Exchange 10 case).
const LACKING_LOGS: &str = "0x06dede7eac60a0a12fd90b958dc9d810821e3cfe8ebe9019f59994188eb31793";
/// The swap's sender: 34 transactions, a small history.
const EOA: &str = "0x5e903981f9c8fce6c2c48214e3c8056de91c291b";
/// The 1inch executor the swap went through.
const EXECUTOR: &str = "0xe37e799d5077682fa0a244d46e5649f71457bd09";
const CCV2: &str = "0x612e1726435fe38dd49a0b35b4065b56f49c8f11";
const WETH: &str = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";

fn infura(set: &str) -> EthRpc {
    let key = env_or("CT_INFURA_KEY", INFURA_TEST_KEY);
    let t = Redacted {
        inner: Fixtures::open(set),
        secret: key.clone(),
    };
    EthRpc::infura_with(INFURA_API, key, std::sync::Arc::new(t))
}

async fn verify(rec: &AccountRecording, s: &EthRpc) -> Verification {
    let sources: [&dyn FactSource; 1] = [s];
    verify_account_recording(rec, &sources, 0, &mut |_| {}).await
}

#[tokio::test]
async fn a_swap_read_from_alchemy_agrees_with_infura() {
    // With the sender's native history: it knows everything the sender did in the block
    // (here a second transaction, a token approval), so its balance can be explained.
    let rec = read_by_alchemy("al_read_swap", &[SWAP], &[(EOA, None)]).await;
    let inf = infura("inf_swap");
    let f = inf.tx(SWAP, None).await.unwrap().unwrap();
    assert_eq!((f.block_height, f.tx_index), (SWAP_BLOCK, Some(215)));
    // No traces: internal transfers are not seen in the transaction...
    assert!(!f.sees.internal);
    assert!(
        rec.txs[SWAP]
            .transfers
            .iter()
            .any(|t| t.kind == TransferKind::Internal)
    );
    // ...but each is confirmed by its receiver's or sender's balance in the block.
    let v = verify(&rec, &inf).await;
    assert_eq!(v.transactions.unverified, 0, "{:#?}", v.findings);
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
}

#[tokio::test]
async fn other_activity_in_the_block_leaves_internal_transfers_a_stated_gap() {
    // The swap alone: its sender also sent a token approval in that block, which the trace
    // never read, so no balance confirms the ether it got back.
    let rec = read_by_alchemy("al_read_swap", &[SWAP], &[]).await;
    let v = verify(&rec, &infura("inf_swap")).await;
    assert!(!v.passed());
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert!(
        v.findings
            .iter()
            .any(|f| f.detail.contains("balance check") && f.detail.contains("the trace knows")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn an_internal_transfer_the_balance_does_not_show_is_a_gap_not_wrong() {
    let mut rec = read_by_alchemy("al_read_swap", &[SWAP], &[(EOA, None)]).await;
    let inf = infura("inf_swap");
    let t = rec.txs.get_mut(SWAP).unwrap();
    for x in t
        .transfers
        .iter_mut()
        .filter(|x| x.kind == TransferKind::Internal)
    {
        x.amount.raw += 1;
    }
    let v = verify(&rec, &inf).await;
    assert!(!v.passed());
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.unverified, 1);
    assert!(
        v.findings
            .iter()
            .any(|f| f.detail.contains("balance check")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn a_token_moved_elsewhere_is_wrong() {
    let mut rec = read_by_alchemy("al_read_swap", &[SWAP], &[]).await;
    let inf = infura("inf_swap");
    let t = rec.txs.get_mut(SWAP).unwrap();
    let k = t
        .transfers
        .iter()
        .position(|x| x.kind == TransferKind::Token)
        .unwrap();
    t.transfers[k].to = Address::parse(Chain::Ethereum, EOA).unwrap();
    let v = verify(&rec, &inf).await;
    assert_eq!(v.count(Severity::Mismatch), 1, "{:#?}", v.findings);
}

#[tokio::test]
async fn a_transfer_blockscout_lacked_is_confirmed() {
    let rec = read_by_alchemy("al_read_lacking", &[LACKING_LOGS], &[]).await;
    let v = verify(&rec, &infura("inf_lacking")).await;
    assert_eq!(v.transactions.agreed, 1, "{:#?}", v.findings);
    assert!(v.findings.is_empty(), "{:#?}", v.findings);
}

#[tokio::test]
async fn a_native_history_agrees_by_balance_and_nonce() {
    let rec = read_by_alchemy("al_read_history", &[], &[(EOA, None)]).await;
    let inf = infura("inf_history");
    let v = verify(&rec, &inf).await;
    assert_eq!(v.histories.agreed, 1, "{:#?} {:?}", v.findings, v.gaps);
    assert_eq!(v.histories.unverified + v.histories.mismatched, 0);

    // A whole transaction left out (its transfer and its fee): nothing names it, but the sum
    // and the count no longer match: a stated gap, never "wrong".
    let mut short = rec.clone();
    let gone = short
        .history
        .values()
        .flat_map(|p| p.fees.iter())
        .find(|f| f.tx_hash != SWAP)
        .unwrap()
        .tx_hash
        .clone();
    for p in short.history.values_mut() {
        p.fees.retain(|f| f.tx_hash != gone);
        p.transfers.retain(|t| t.tx_hash != gone);
    }
    let v = verify(&short, &inf).await;
    assert_eq!(v.histories.unverified, 1, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert!(
        v.findings
            .iter()
            .any(|f| f.detail.contains("not confirmed by mainnet.infura.io")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn a_history_not_read_to_its_end_is_checked_to_the_block_before_its_last() {
    // The history cut after a block in which the address sent a transaction, as a reader
    // that stops at a page holds it: that block may continue on the next page, so the sum and
    // the count stop at the block before, without its transaction.
    let mut rec = read_by_alchemy("al_read_history", &[], &[(EOA, None)]).await;
    let mut sent: Vec<u64> = rec
        .history
        .values()
        .flat_map(|p| p.fees.iter().map(|f| f.block_height))
        .collect();
    sent.sort();
    let cut = sent[2];
    for p in rec.history.values_mut() {
        p.fees.retain(|f| f.block_height <= cut);
        p.transfers.retain(|t| t.block_height <= cut);
        p.next = Some("more".into());
    }
    let v = verify(&rec, &infura("inf_history_cut")).await;
    assert_eq!(v.histories.agreed, 1, "{:#?} {:?}", v.findings, v.gaps);
    assert_eq!(v.histories.unverified + v.histories.mismatched, 0);
}

#[tokio::test]
async fn a_wide_token_history_is_checked_by_its_balance_and_says_so() {
    let rec = read_by_alchemy("al_read_token", &[], &[(EOA, Some(CCV2))]).await;
    let v = verify(&rec, &infura("inf_token")).await;
    assert_eq!(v.histories.agreed, 1, "{:#?} {:?}", v.findings, v.gaps);
    assert!(
        v.findings.iter().any(
            |f| f.severity == Severity::Note && f.detail.contains("token balance at both ends")
        ),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn token_logs_within_a_window() {
    let inf = infura("inf_logs");
    let span = Span {
        from_block: SWAP_BLOCK - 4_000,
        to_block: SWAP_BLOCK + 4_000,
        from_time: None,
        to_time: None,
    };
    let h = inf.history(EOA, Some(CCV2), span).await.unwrap();
    assert!(h.sees.token && !h.sees.native && !h.sees_fees);
    assert_eq!(h.moves.len(), 1, "{h:#?}");
    let m = &h.moves[0];
    assert_eq!((m.tx_hash.as_str(), m.block), (SWAP, SWAP_BLOCK));
    assert_eq!((m.m.from.as_str(), m.m.to.as_str()), (EOA, EXECUTOR));
    assert_eq!(m.m.amount, 28_748_615_610_000_000_000);
    // WETH: its Deposit and Withdrawal events are moves from and to the contract.
    let span = Span {
        from_block: SWAP_BLOCK,
        to_block: SWAP_BLOCK,
        from_time: None,
        to_time: None,
    };
    let w = inf.history(EXECUTOR, Some(WETH), span).await.unwrap();
    assert!(
        w.moves
            .iter()
            .any(|l| l.tx_hash == SWAP && l.m.from == EXECUTOR && l.m.to == WETH),
        "{w:#?}"
    );
}

/// Refuses every request, echoing the URL (which holds the key) in its error.
struct Refusing;

#[async_trait::async_trait]
impl ct_providers::Transport for Refusing {
    async fn get_text(&self, source_name: &str, url: &str) -> ct_providers::Result<String> {
        self.post_json_text(source_name, url, "").await
    }

    async fn post_json_text(
        &self,
        source_name: &str,
        url: &str,
        _body: &str,
    ) -> ct_providers::Result<String> {
        Err(ct_providers::ProviderError::Rejected {
            source_name: source_name.into(),
            status: 401,
            body: format!("invalid project id in {url}"),
        })
    }
}

#[tokio::test]
async fn the_key_never_shows_in_an_error() {
    let inf = EthRpc::infura_with(INFURA_API, INFURA_TEST_KEY, std::sync::Arc::new(Refusing));
    let e = inf.check().await.unwrap_err().to_string();
    assert!(e.contains("<key>"), "{e}");
    assert!(!e.contains(INFURA_TEST_KEY), "{e}");
}

/// Infura with contract names looked up on Sourcify (ADR-0024), answers saved in `set`.
fn infura_named(set: &str) -> EthRpc {
    infura(set).with_names(Fixtures::open(&format!("{set}_sourcify")))
}

const TIP_2019: u64 = 26_567_000;
/// Exchange 10 case: the busy exchange wallet the stolen USDT reached (86,586 sent by then).
const BUSY_WALLET: &str = "0xf71afe21cd32959113fc47ae2ef886b43a9413d5";
/// Exchange 10 case: the hacker's address (a few transactions).
const QUIET_WALLET: &str = "0x8bb65fb263585d04a139d4213cc6a96637fd1fc5";
const SEAPORT: &str = "0x00000000000000adc04c56bf30ac9d3c0aaf14dc";
const SAFE_1_1_1: &str = "0x1db92e2eebc8e0c075a02bea49a2935bcd2dfcf4";
const SAFE_1_1_1_CODE: &str = "0xaea7d4252f6245f301e540cfbee27d3a88de543af8e49c5c62405d5499fab7e5";

fn summary(address: &str, contract: bool, count: u64, at_least: bool) -> ct_core::AccountSummary {
    ct_core::AccountSummary {
        address: Address::parse(Chain::Ethereum, address).unwrap(),
        is_contract: contract,
        contract_name: None,
        contract_name_source: None,
        code_hash: None,
        tx_count: count,
        token_transfer_count: 0,
        tx_count_at_least: at_least,
        token_transfer_count_at_least: false,
        balance: 0,
        first_seen: None,
        last_seen: None,
    }
}

fn with_accounts(accounts: Vec<ct_core::AccountSummary>) -> AccountRecording {
    AccountRecording {
        chain: Some(Chain::Ethereum),
        accounts: accounts
            .into_iter()
            .map(|a| (a.address.to_string(), a))
            .collect(),
        tip_height: Some(TIP_2019),
        history_source: Some("eth-mainnet.g.alchemy.com".into()),
        tx_source: Some("eth-mainnet.g.alchemy.com".into()),
        ..Default::default()
    }
}

fn seaport() -> ct_core::AccountSummary {
    let mut s = summary(SEAPORT, true, 5, false);
    s.contract_name = Some("Seaport".into());
    s.contract_name_source = Some("sourcify.dev".into());
    s
}

#[tokio::test]
async fn activity_bands_names_and_code_checked_by_infura_and_sourcify() {
    let inf = infura_named("inf_names");
    let seaport_code = inf.code_hash(SEAPORT).await.unwrap().unwrap();
    let mut sea = seaport();
    sea.code_hash = Some(seaport_code);
    let mut safe = summary(SAFE_1_1_1, true, 40, false);
    safe.code_hash = Some(SAFE_1_1_1_CODE.into());
    let rec = with_accounts(vec![
        // At least 10,000: its sent count alone reaches the band.
        summary(BUSY_WALLET, false, 10_000, true),
        // Under 1,000: what it sent agrees; what it received is not counted (a note).
        summary(QUIET_WALLET, false, 12, false),
        sea,
        safe,
    ]);
    let v = verify(&rec, &inf).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.addresses.agreed, 4, "{:#?}", v.findings);
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
    let notes: Vec<&str> = v
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Note)
        .map(|f| f.detail.as_str())
        .collect();
    assert!(
        notes
            .iter()
            .any(|d| d.contains("what it received is not counted")),
        "{notes:#?}"
    );
    assert!(
        notes
            .iter()
            .any(|d| d.contains("contract name Seaport") && d.contains("sourcify.dev")),
        "{notes:#?}"
    );
}

#[tokio::test]
async fn a_wrong_name_is_wrong_and_unchecked_counts_are_gaps() {
    let inf = infura_named("inf_names");
    // A name the verified source does not have: wrong.
    let mut misnamed = seaport();
    misnamed.contract_name = Some("UniswapV2Router02".into());
    let v = verify(&with_accounts(vec![misnamed]), &inf).await;
    assert_eq!(v.addresses.mismatched, 1, "{:#?}", v.findings);
    assert!(
        v.findings
            .iter()
            .any(|f| f.detail.contains("names its verified source Seaport")),
        "{:#?}",
        v.findings
    );
    // A busy contract that its code hash, read again, shows is not a wallet: nothing counts
    // a contract's activity, and nothing rests on it (a contract ends the trace whatever its
    // activity): a note.
    let mut busy = summary(SEAPORT, true, 10_000, true);
    busy.code_hash = inf.code_hash(SEAPORT).await.unwrap();
    let v = verify(&with_accounts(vec![busy]), &inf).await;
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
    assert!(
        v.findings
            .iter()
            .any(|f| f.severity == Severity::Note && f.detail.contains("nothing rests on it")),
        "{:#?}",
        v.findings
    );
    // A busy contract recorded without its code hash (before ADR-0024): whether it is a
    // wallet is not checked, so its count is needed; a busy contract wallet (here by the name
    // read before ADR-0024), which the busy-wallet check applies to; and code that differs now
    // (it may have changed since): not verified, never wrong.
    let mut wallet = summary(SEAPORT, true, 10_000, true);
    wallet.contract_name = Some("GnosisSafeProxy".into());
    let mut other_code = summary(SAFE_1_1_1, true, 40, false);
    other_code.code_hash = Some(format!("0x{}", "11".repeat(32)));
    let v = verify(
        &with_accounts(vec![summary(SEAPORT, true, 10_000, true)]),
        &inf,
    )
    .await;
    assert!(!v.passed());
    assert!(!v.gaps.is_empty(), "{:#?}", v.findings);
    let rec = with_accounts(vec![wallet, other_code]);
    let v = verify(&rec, &inf).await;
    assert!(!v.passed());
    assert_eq!(v.addresses.mismatched, 0, "{:#?}", v.findings);
    assert_eq!(v.addresses.unverified, 2, "{:#?}", v.findings);
    for text in [
        "no source counts a contract's activity",
        "code: recorded hash",
    ] {
        assert!(
            v.findings.iter().any(|f| f.detail.contains(text)),
            "{text}: {:#?}",
            v.findings
        );
    }
}

/// One real deposit into each kind of canonical bridge the trace's reader decodes (the same
/// as `ct-providers`' reader tests; ADR-0025).
const BRIDGE_DEPOSITS: [&str; 7] = [
    "0x1663b720bfc6f4ea87c68b69c4b6e899ebfb586a9ff91126fe69283b6359cddd",
    "0x274dd9d7e37dd2954df57f2a3ddf7a5f124f28ab5369cdc53367afb30c252095",
    "0x97650793dc509a9049061aaaf2fcb7133a8f12007cad2011f6f1d00bb9462fd2",
    "0x6ee7309de9a4a500abaf63fde963c23362ab6bc8f419776e4c0f4d3d48e78ec1",
    "0x251b89116ae0b27d984118dd9d5b5510db8cb7ade80c9bf8576e95d57b008cb4",
    "0x6774b5269eea0e011770f766d5289e5c4945ab971db3f5c85611f6fced57eb91",
    "0x0592ad1f875171d05b69bff9aa253f59048df4646da59dd508aadf9b5bd6166b",
];

fn about_deposits(v: &Verification) -> Vec<&ct_verify::Finding> {
    v.findings
        .iter()
        .filter(|f| f.detail.contains("bridge deposit"))
        .collect()
}

#[tokio::test]
async fn bridge_deposits_read_by_the_trace_agree_with_infura() {
    let rec = read_by_alchemy("al_read_bridges", &BRIDGE_DEPOSITS, &[]).await;
    let inf = infura("inf_bridges");
    for h in BRIDGE_DEPOSITS {
        // Each read by both, each by its own code: one deposit, the same.
        let ours = rec.txs[h].bridge_deposits.as_ref().unwrap();
        let theirs = inf.tx(h, None).await.unwrap().unwrap().deposits.unwrap();
        assert_eq!((ours.len(), theirs.len()), (1, 1), "{h}");
        let (a, b) = (&ours[0], &theirs[0]);
        assert_eq!(
            (
                a.index,
                a.contract.as_str(),
                a.relay.as_ref().map(|r| r.as_str()),
                a.depositor.as_ref().map(|d| d.as_str()),
                a.recipient.as_str(),
                a.token.as_ref().map(|t| t.as_str()),
                a.remote_token.as_deref(),
                a.amount
            ),
            (
                b.index,
                b.contract.as_str(),
                b.relay.as_deref(),
                b.depositor.as_deref(),
                b.recipient.as_str(),
                b.token.as_deref(),
                b.remote_token.as_deref(),
                b.amount
            ),
            "{h}"
        );
    }
    let v = verify(&rec, &inf).await;
    assert!(about_deposits(&v).is_empty(), "{:#?}", v.findings);
}

/// ADR-0028: Scroll (ether through the router and direct, USDT, WETH), Linea (ether,
/// WBTC), StarkGate (ether with its fee, USDC), Ronin (ether, WETH, USDC) and an Arbitrum
/// retryable ticket carrying ether.
const MORE_BRIDGE_DEPOSITS: [&str; 12] = [
    "0x59f2c947f79ac1cd534b331917a6c25ead145dffaf43eb2a950a8c011ca02173",
    "0x91ca03f79456915dd8b5bc17fa284c13d648aee0ec6e80e6a72663fe939360b6",
    "0x1286afaca20032cfb180cccbebc5c29753dd0a98fe32d561eb2c2b7d178d5356",
    "0xedc2857fa3763c4b94977cfaf010b900c29ffe1eaa03f200ef9c9cabe76d107e",
    "0x9ac5ae5267ad26adaaa7fcbf7b5e907522d8d86006d468b833fbe48328c00ddb",
    "0x8189d2f3ba34dd1c3765ad4e6851bb7066e5e600d6a53c6047df29963fb7ae6d",
    "0xcd883815866bac84ad35afaec9480685b99efd2f47a9e2aa482204daea8b8428",
    "0x2d86e1c27fc696058345543f65acaf875f3cca0cb0dbfb2d440dce36128847f9",
    "0x40af201108925168e2fe3303357b856f7eebaeab8e50b021866d3ba49e061bff",
    "0xcaac5fc1d5f24803e68625194fc58fb7ff1a7e88bc5cefb744400f568d7cf4eb",
    "0xcf7c15978c210988ee54538d72da9c7bae9faf23235092e9234a604277c66530",
    "0x422f6d428ce26cffd150fec74f9f06de9193f7d6777e2bd00801292b2a97d2b5",
];

#[tokio::test]
async fn more_bridge_deposits_read_by_the_trace_agree_with_infura() {
    let rec = read_by_alchemy("al_read_bridges_more", &MORE_BRIDGE_DEPOSITS, &[]).await;
    let inf = infura("inf_bridges_more");
    let mut fees = (0, 0);
    for h in MORE_BRIDGE_DEPOSITS {
        let ours = rec.txs[h].bridge_deposits.as_ref().unwrap();
        let theirs = inf.tx(h, None).await.unwrap().unwrap().deposits.unwrap();
        assert_eq!((ours.len(), theirs.len()), (1, 1), "{h}");
        let (a, b) = (&ours[0], &theirs[0]);
        assert_eq!(
            (
                a.index,
                a.contract.as_str(),
                a.relay.as_ref().map(|r| r.as_str()),
                a.depositor.as_ref().map(|d| d.as_str()),
                a.recipient.as_str(),
                a.token.as_ref().map(|t| t.as_str()),
                a.remote_token.as_deref(),
                a.amount,
                a.fee.stated,
                a.fee.unstated,
                a.fee.refund_to.as_deref(),
            ),
            (
                b.index,
                b.contract.as_str(),
                b.relay.as_deref(),
                b.depositor.as_deref(),
                b.recipient.as_str(),
                b.token.as_deref(),
                b.remote_token.as_deref(),
                b.amount,
                b.fee,
                b.fee_unstated,
                b.refund_to.as_deref(),
            ),
            "{h}"
        );
        fees.0 += usize::from(a.fee.stated.is_some());
        fees.1 += usize::from(a.fee.unstated);
    }
    // StarkGate's ether fee and the ticket's; Scroll's two ether deposits.
    assert_eq!(fees, (2, 2));
    let v = verify(&rec, &inf).await;
    assert!(about_deposits(&v).is_empty(), "{:#?}", v.findings);
    // A fee the receipt does not record is wrong.
    let h = MORE_BRIDGE_DEPOSITS[6];
    let mut bad = rec.clone();
    let d = bad
        .txs
        .get_mut(h)
        .unwrap()
        .bridge_deposits
        .as_mut()
        .unwrap();
    d[0].fee.stated = d[0].fee.stated.map(|f| f + 1);
    let v = verify(&bad, &inf).await;
    let f = about_deposits(&v);
    assert!(
        !f.is_empty() && f.iter().all(|f| f.severity == Severity::Mismatch),
        "{:#?}",
        v.findings
    );
}

/// ADR-0030: ZKsync deposits of every layout. Ether into Abstract and into Era through the
/// Bridgehub, into Era at its own contract, through the shared bridge before the asset router
/// and before the shared bridge; USDT into GRVT and USDC into Era (by the legacy bridge)
/// through the token vault; a token into Cronos zkEVM before the vault; USDT through the
/// legacy bridge before the shared bridge.
const ZKSYNC_DEPOSITS: [&str; 8] = [
    "0x90a9c988fe174474b1c302991f1a618931363742a1a54403e40d0c8c0fe64e10",
    "0xe5a4bb584a9e237d1d48dcdd641dc7bb7e04b3a87d69cfb1bb393907b4660227",
    "0xd52ce4925b24322883a1f9f242ea7127bcca52bbdd07f042f97c13a3d989ff87",
    "0xe5aa256ac584422dd1aee7da47a59ee8649c78b355bca35adfc6589f86db1aaa",
    "0x18aca3047aca0454cb749208adff3a980fb8c2e8d27deae4a97cb66a475acd70",
    "0x1646210117e392add50a3466392ab03a413a1dd3f543c703e674e56b501b2c89",
    "0xc81586afcf21ec0247c964fc85b881a06fbdbc18c635f53c6e57e9d80b215b7c",
    "0x9829c6c715f1b33fa6c1ed984f9766c4311154258cfc1497a51e94af70c87e59",
];

#[tokio::test]
async fn zksync_deposits_read_by_the_trace_agree_with_infura() {
    let rec = read_by_alchemy("al_read_bridges_zksync", &ZKSYNC_DEPOSITS, &[]).await;
    let inf = infura("inf_bridges_zksync");
    let mut named = (0, 0);
    for h in ZKSYNC_DEPOSITS {
        let ours = rec.txs[h].bridge_deposits.as_ref().unwrap();
        let theirs = inf.tx(h, None).await.unwrap().unwrap().deposits.unwrap();
        assert_eq!((ours.len(), theirs.len()), (1, 1), "{h}");
        let (a, b) = (&ours[0], &theirs[0]);
        let lower = |x: &ct_core::Address| x.as_str().to_ascii_lowercase();
        assert_eq!(
            (
                a.index,
                lower(&a.contract),
                a.depositor.as_ref().map(lower),
                a.recipient.as_str(),
                a.token.as_ref().map(lower),
                a.amount,
                a.fee.stated,
                a.fee.refund_to.as_deref(),
                a.to_chain.as_ref().map(|c| c.id),
                a.to_chain
                    .as_ref()
                    .and_then(|c| c.contract.as_ref())
                    .map(lower),
            ),
            (
                b.index,
                b.contract.clone(),
                b.depositor.clone(),
                b.recipient.as_str(),
                b.token.clone(),
                b.amount,
                b.fee,
                b.refund_to.as_deref(),
                b.chain_id,
                b.chain_contract.clone(),
            ),
            "{h}"
        );
        named.0 += usize::from(b.chain_id.is_some());
        named.1 += usize::from(b.chain_contract.is_some());
    }
    // Six records name their chain; in three a chain's request names the recipient.
    assert_eq!(named, (6, 3));
    let v = verify(&rec, &inf).await;
    assert!(about_deposits(&v).is_empty(), "{:#?}", v.findings);
    // Another chain than the record names, or a chain contract the Bridgehub does not name for
    // it, is wrong.
    let h = ZKSYNC_DEPOSITS[0];
    for change in [
        |c: &mut ct_core::ToChain| c.id = 324,
        |c: &mut ct_core::ToChain| {
            c.contract = Some(
                ct_core::Address::parse(
                    ct_core::Chain::Ethereum,
                    "0x32400084c286cf3e17e7b677ea9583e60a000324",
                )
                .unwrap(),
            )
        },
    ] {
        let mut bad = rec.clone();
        let d = bad
            .txs
            .get_mut(h)
            .unwrap()
            .bridge_deposits
            .as_mut()
            .unwrap();
        change(d[0].to_chain.as_mut().unwrap());
        let v = verify(&bad, &inf).await;
        let f = about_deposits(&v);
        assert!(
            !f.is_empty() && f.iter().all(|f| f.severity == Severity::Mismatch),
            "{:#?}",
            v.findings
        );
    }
}

/// ADR-0031: deposits into Hop's Ethereum bridges, which name no depositor. Ether to
/// Arbitrum Nova, to Polygon through a router and to Polygon zkEVM; USDC to Gnosis with a
/// relayer fee; USDT to Polygon through an aggregator; DAI to Gnosis; HOP to Base.
const HOP_DEPOSITS: [&str; 7] = [
    "0x118962444151a07f61cd2ea1350b5d138757d8ce4ec74683e3143c195653a215",
    "0xafcf201d07e3b7065ecf14196d27d2f7e54ca370d19dd3141833d2e0650fe56d",
    "0x0e6a920b3b1883a5e9eb3d35bdeafc2c6eb0cecf29281ee217fdcf8a55a25a39",
    "0x1a141d0f64150f73b08ad2cdf9359aedd0a46bc0e5f2b819ea23bcce714b45ca",
    "0xf16139e0fb8c7e5ff2585b988b8fea5ff735925a17a74f0cfaad8818790f81b8",
    "0x98d219b4228c40093edff01a72facb8a9d6092682aac0606f39213bedf6131e5",
    "0xb247c67efdcf465863ce3079363e8079d2eb893ac889eb7ce38422887e6d63cb",
];

#[tokio::test]
async fn hop_deposits_read_by_the_trace_agree_with_infura() {
    let rec = read_by_alchemy("al_read_bridges_hop", &HOP_DEPOSITS, &[]).await;
    let inf = infura("inf_bridges_hop");
    let mut tokens = 0;
    for h in HOP_DEPOSITS {
        let ours = rec.txs[h].bridge_deposits.as_ref().unwrap();
        let theirs = inf.tx(h, None).await.unwrap().unwrap().deposits.unwrap();
        assert_eq!((ours.len(), theirs.len()), (1, 1), "{h}");
        let (a, b) = (&ours[0], &theirs[0]);
        let lower = |x: &ct_core::Address| x.as_str().to_ascii_lowercase();
        // The token from the reader's list, and from the bridge itself on Infura.
        assert_eq!(
            (
                a.index,
                lower(&a.contract),
                a.depositor.as_ref().map(lower),
                a.recipient.as_str(),
                a.token.as_ref().map(lower),
                a.amount,
                a.fee.stated,
                a.to_chain.as_ref().map(|c| c.id),
            ),
            (
                b.index,
                b.contract.clone(),
                None,
                b.recipient.as_str(),
                b.token.clone(),
                b.amount,
                b.fee,
                b.chain_id,
            ),
            "{h}"
        );
        tokens += usize::from(b.token.is_some());
    }
    assert_eq!(tokens, 4);
    let v = verify(&rec, &inf).await;
    assert!(about_deposits(&v).is_empty(), "{:#?}", v.findings);
    // Another token, chain, fee or a depositor the record does not name is wrong.
    let usdc = HOP_DEPOSITS[3];
    for change in [
        |d: &mut ct_core::BridgeDeposit| d.token = None,
        |d: &mut ct_core::BridgeDeposit| d.to_chain.as_mut().unwrap().id = 137,
        |d: &mut ct_core::BridgeDeposit| {
            d.amount += 10_000;
            d.fee.stated = None
        },
        |d: &mut ct_core::BridgeDeposit| {
            d.depositor = Some(
                ct_core::Address::parse(
                    ct_core::Chain::Ethereum,
                    "0x3a23f943181408eac424116af7b7790c94cb97a5",
                )
                .unwrap(),
            )
        },
    ] {
        let mut bad = rec.clone();
        let d = bad
            .txs
            .get_mut(usdc)
            .unwrap()
            .bridge_deposits
            .as_mut()
            .unwrap();
        change(&mut d[0]);
        let v = verify(&bad, &inf).await;
        let f = about_deposits(&v);
        assert!(
            !f.is_empty() && f.iter().all(|f| f.severity == Severity::Mismatch),
            "{:#?}",
            v.findings
        );
    }
}

/// Real deposits into Hop's CCTP bridge for USDC (as `ct-providers`' reader tests): to OP
/// Mainnet, Base, Polygon and Arbitrum One, and to Base through an aggregator's contract.
const HOP_CCTP_DEPOSITS: [&str; 5] = [
    "0x7935f422e57b9409850c8d6a63b41021d5c30946db46da0a7a962804416c67d4",
    "0x619bea6267e5a48586f341a97f89224076149f59cf1ab555a2e9f42b31ec5ab6",
    "0xddeaade58d1f14f59ecb6c71cef4da89cd287b834f6aacb12901d390f74cae05",
    "0x60c9842c6be7e66e056f50fff80eb872dd71b6de81c17fec45bfca2b1cf2f65a",
    "0x2ba23b18ef8fec8055e92b0392aea9484c53ad3fe2e803375e2a418a48dcdb0a",
];

#[tokio::test]
async fn hop_cctp_deposits_read_by_the_trace_agree_with_infura() {
    let rec = read_by_alchemy("al_read_bridges_hop_cctp", &HOP_CCTP_DEPOSITS, &[]).await;
    let inf = infura("inf_bridges_hop_cctp");
    for h in HOP_CCTP_DEPOSITS {
        let ours = rec.txs[h].bridge_deposits.as_ref().unwrap();
        let theirs = inf.tx(h, None).await.unwrap().unwrap().deposits.unwrap();
        assert_eq!((ours.len(), theirs.len()), (1, 1), "{h}");
        let (a, b) = (&ours[0], &theirs[0]);
        let lower = |x: &ct_core::Address| x.as_str().to_ascii_lowercase();
        // The token from the reader's constant, and from the bridge itself on Infura (the
        // token Circle burned).
        assert_eq!(
            (
                a.index,
                lower(&a.contract),
                a.depositor.as_ref().map(lower),
                a.recipient.as_str(),
                a.token.as_ref().map(lower),
                a.amount,
                a.fee.stated,
                a.to_chain.as_ref().map(|c| c.id),
            ),
            (
                b.index,
                b.contract.clone(),
                None,
                b.recipient.as_str(),
                b.token.clone(),
                b.amount,
                b.fee,
                b.chain_id,
            ),
            "{h}"
        );
        assert_eq!(
            b.token.as_deref(),
            Some("0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48")
        );
    }
    let v = verify(&rec, &inf).await;
    assert!(about_deposits(&v).is_empty(), "{:#?}", v.findings);
    // Another recipient, chain or fee split is wrong.
    for change in [
        |d: &mut ct_core::BridgeDeposit| d.recipient = format!("0x{}", "11".repeat(20)),
        |d: &mut ct_core::BridgeDeposit| d.to_chain.as_mut().unwrap().id = 42161,
        |d: &mut ct_core::BridgeDeposit| {
            d.amount += 10_000;
            d.fee.stated = None
        },
    ] {
        let mut bad = rec.clone();
        let d = bad
            .txs
            .get_mut(HOP_CCTP_DEPOSITS[0])
            .unwrap()
            .bridge_deposits
            .as_mut()
            .unwrap();
        change(&mut d[0]);
        let v = verify(&bad, &inf).await;
        let f = about_deposits(&v);
        assert!(
            !f.is_empty() && f.iter().all(|f| f.severity == Severity::Mismatch),
            "{:#?}",
            v.findings
        );
    }
}

#[tokio::test]
async fn a_bridge_deposit_changed_missing_or_added_is_wrong() {
    let base = read_by_alchemy("al_read_bridges", &BRIDGE_DEPOSITS, &[]).await;
    let inf = infura("inf_bridges");
    let h = BRIDGE_DEPOSITS[3];
    let deposits = |rec: &mut AccountRecording| {
        rec.txs
            .get_mut(h)
            .unwrap()
            .bridge_deposits
            .as_mut()
            .unwrap()
            .clone()
    };
    let check = |rec: AccountRecording, want: &'static str| {
        let inf = &inf;
        async move {
            let v = verify(&rec, inf).await;
            let f = about_deposits(&v);
            assert!(
                !f.is_empty()
                    && f.iter()
                        .all(|f| f.severity == Severity::Mismatch && f.subject == h),
                "{:#?}",
                v.findings
            );
            assert!(f.iter().any(|f| f.detail.contains(want)), "{f:#?}");
        }
    };
    // Another recipient.
    let mut rec = base.clone();
    let mut d = deposits(&mut rec);
    d[0].recipient = EOA.into();
    rec.txs.get_mut(h).unwrap().bridge_deposits = Some(d);
    check(rec, "no such deposit").await;
    // None read: the receipt's deposit is missing.
    let mut rec = base.clone();
    rec.txs.get_mut(h).unwrap().bridge_deposits = Some(Vec::new());
    check(rec, "lacks").await;
    // One more than the receipt records.
    let mut rec = base.clone();
    let mut d = deposits(&mut rec);
    let mut extra = d[0].clone();
    extra.index += 1;
    d.push(extra);
    rec.txs.get_mut(h).unwrap().bridge_deposits = Some(d);
    check(rec, "no such deposit").await;
    // Read before deposits were (older recordings): nothing to check, nothing wrong.
    let mut rec = base.clone();
    rec.txs.get_mut(h).unwrap().bridge_deposits = None;
    let v = verify(&rec, &inf).await;
    assert!(about_deposits(&v).is_empty(), "{:#?}", v.findings);
}

// ---- pairing by amount on real deposits (ADR-0031, ADR-0032) ---------------------------

/// The Ethereum labels of the built-in packs `names` (`data/labels/<name>.toml`), each
/// address with its group's entity, as bridges.
fn pack_labels(names: &[&str]) -> ct_trace::labels::MemoryLabels {
    let mut labels = Vec::new();
    for name in names {
        let path = format!(
            "{}/../../data/labels/{name}.toml",
            env!("CARGO_MANIFEST_DIR")
        );
        let pack: toml::Value = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for g in pack["group"].as_array().unwrap() {
            let addresses = g.get("ethereum").and_then(|v| v.as_array());
            for a in addresses.into_iter().flatten() {
                labels.push(ct_core::Label {
                    address: Address::parse(Chain::Ethereum, a.as_str().unwrap()).unwrap(),
                    entity: g["entity"].as_str().unwrap().into(),
                    category: ct_core::EntityCategory::Bridge,
                    claim: ct_core::Claim::Attribution {
                        source: (*name).into(),
                        confidence: ct_core::Confidence::High,
                        as_of: None,
                        url: None,
                    },
                    note: None,
                });
            }
        }
    }
    ct_trace::labels::MemoryLabels::new(labels)
}

/// Each record of the real deposits `hashes` is the trace's match for every transfer of its
/// amount into its bridge from outside it, in its asset (or in ether, for a record of WETH),
/// with the labels the app ships; and there is at least one such transfer.
fn assert_paired(rec: &AccountRecording, packs: &[&str], hashes: &[&str]) {
    use ct_trace::account::BridgeOutcome;
    use ct_trace::labels::LabelLookup;
    let labels = pack_labels(packs);
    let weth = Address::parse(Chain::Ethereum, WETH).unwrap();
    for h in hashes {
        let tx = &rec.txs[*h];
        for d in tx.bridge_deposits.as_ref().unwrap() {
            let Some(entity) = labels.lookup(&d.contract).map(|l| l.entity) else {
                continue;
            };
            let of = |a: &Address| labels.lookup(a).is_some_and(|l| l.entity == entity);
            let k = d.amount + d.fee.stated.unwrap_or(0);
            let paying: Vec<&ct_core::Transfer> = tx
                .transfers
                .iter()
                .filter(|t| {
                    let asset = t.asset.contract == d.token
                        || (d.token.as_ref() == Some(&weth) && t.asset.contract.is_none());
                    asset && t.amount.raw == k && of(&t.to) && !of(&t.from)
                })
                .collect();
            assert!(!paying.is_empty(), "{h}: no transfer paid {d:?}");
            for t in paying {
                let o = ct_trace::account::bridge::match_deposit(
                    tx,
                    &t.from,
                    &t.to,
                    &t.asset,
                    k,
                    &labels,
                    ct_core::Confidence::Medium,
                );
                let BridgeOutcome::Recorded { deposit, wrap, .. } = &o else {
                    panic!("{h}: {t:?}: {o:?}")
                };
                assert_eq!(**deposit, *d, "{h}");
                assert_eq!(
                    wrap.is_some(),
                    t.asset.contract.is_none() && d.token.is_some()
                );
            }
        }
    }
}

/// Real Synapse deposits (as `ct-providers`' reader tests): nUSD through the zap, FRAX
/// through the router, ether through the router, the zap and the earlier Nerve zap (wrapped
/// as WETH), stablecoins turned into nUSD in the router; and a redeem, which records none.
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

#[tokio::test]
async fn synapse_deposits_read_by_the_trace_agree_with_infura() {
    let rec = read_by_alchemy("al_read_bridges_synapse", &SYNAPSE_TXS, &[]).await;
    let inf = infura("inf_bridges_synapse");
    let (mut read, mut swaps) = (0, 0);
    for h in SYNAPSE_TXS {
        let ours = rec.txs[h].bridge_deposits.as_ref().unwrap();
        let theirs = inf.tx(h, None).await.unwrap().unwrap().deposits.unwrap();
        assert_eq!(ours.len(), theirs.len(), "{h}");
        for (a, b) in ours.iter().zip(&theirs) {
            let lower = |x: &ct_core::Address| x.as_str().to_ascii_lowercase();
            assert_eq!(
                (
                    a.index,
                    lower(&a.contract),
                    a.depositor.as_ref().map(lower),
                    a.recipient.as_str(),
                    a.token.as_ref().map(lower),
                    a.amount,
                    a.fee.stated,
                    a.to_chain.as_ref().map(|c| c.id),
                    a.swap
                        .as_ref()
                        .map(|s| (s.indexes, s.min_out.clone(), s.deadline.clone())),
                ),
                (
                    b.index,
                    b.contract.clone(),
                    None,
                    b.recipient.as_str(),
                    b.token.clone(),
                    b.amount,
                    b.fee,
                    b.chain_id,
                    b.swap
                        .as_ref()
                        .map(|s| (s.indexes, s.min_out.clone(), s.deadline.clone())),
                ),
                "{h}"
            );
            read += 1;
            swaps += usize::from(b.swap.is_some());
        }
    }
    assert_eq!((read, swaps), (7, 4));
    let v = verify(&rec, &inf).await;
    assert!(about_deposits(&v).is_empty(), "{:#?}", v.findings);
    // Every transfer checked, the ether moved by the zaps and the router into WETH9 by their
    // balances; the router's call to itself with the ether moves nothing, which is said.
    assert!(
        v.findings.iter().all(|f| f.severity == Severity::Note),
        "{:#?}",
        v.findings
    );
    let itself: Vec<_> = v
        .findings
        .iter()
        .filter(|f| f.detail.contains("moves nothing"))
        .collect();
    assert_eq!(itself.len(), 1, "{:#?}", v.findings);
    assert_eq!(itself[0].subject, SYNAPSE_TXS[2]);
    // Another recipient, chain, token or amount, a swap asked or not or on other terms, or a
    // depositor the record does not name is wrong.
    let ether = SYNAPSE_TXS[3];
    for change in [
        |d: &mut ct_core::BridgeDeposit| d.recipient = format!("0x{}", "11".repeat(20)),
        |d: &mut ct_core::BridgeDeposit| d.to_chain.as_mut().unwrap().id = 10,
        |d: &mut ct_core::BridgeDeposit| d.token = None,
        |d: &mut ct_core::BridgeDeposit| d.amount += 1,
        |d: &mut ct_core::BridgeDeposit| d.protocol = ct_core::BridgeProtocol::Synapse,
        |d: &mut ct_core::BridgeDeposit| d.swap = None,
        |d: &mut ct_core::BridgeDeposit| d.swap.as_mut().unwrap().min_out.push('0'),
        |d: &mut ct_core::BridgeDeposit| d.swap.as_mut().unwrap().deadline = "0".into(),
        |d: &mut ct_core::BridgeDeposit| d.swap.as_mut().unwrap().indexes = Some([1, 0]),
        |d: &mut ct_core::BridgeDeposit| {
            d.depositor = Some(
                ct_core::Address::parse(
                    ct_core::Chain::Ethereum,
                    "0x6571d6be3d8460cf5f7d6711cd9961860029d85f",
                )
                .unwrap(),
            )
        },
    ] {
        let mut bad = rec.clone();
        let d = bad
            .txs
            .get_mut(ether)
            .unwrap()
            .bridge_deposits
            .as_mut()
            .unwrap();
        change(&mut d[0]);
        let v = verify(&bad, &inf).await;
        let f = about_deposits(&v);
        assert!(
            !f.is_empty() && f.iter().all(|f| f.severity == Severity::Mismatch),
            "{:#?}",
            v.findings
        );
    }
}

/// The trace pairs each real Synapse record with the transfer that paid it (ether through the
/// wrap), and says that a deposit of stablecoins turned into nUSD first is in another asset.
#[tokio::test]
async fn real_synapse_deposits_are_paired_with_the_transfers_that_paid_them() {
    use ct_trace::account::BridgeOutcome;
    let rec = read_by_alchemy("al_read_bridges_synapse", &SYNAPSE_TXS, &[]).await;
    assert_paired(&rec, &["synapse-bridge"], &SYNAPSE_TXS);
    let labels = pack_labels(&["synapse-bridge"]);
    let router = Address::parse(
        Chain::Ethereum,
        "0x7e7a0e201fd38d3adaa9523da6c109a07118c96a",
    )
    .unwrap();
    for h in &SYNAPSE_TXS[5..7] {
        let tx = &rec.txs[*h];
        let t = tx.transfers.iter().find(|t| t.to == router).unwrap();
        let o = ct_trace::account::bridge::match_deposit(
            tx,
            &t.from,
            &t.to,
            &t.asset,
            t.amount.raw,
            &labels,
            ct_core::Confidence::Medium,
        );
        let BridgeOutcome::NotRecorded { reason } = &o else {
            panic!("{h}: {o:?}")
        };
        assert!(reason.contains("another asset"), "{h}: {reason}");
    }
    // The redeem: nothing entered the bridge.
    let tx = &rec.txs[SYNAPSE_TXS[7]];
    let t = tx.transfers.iter().find(|t| t.to == router).unwrap();
    let o = ct_trace::account::bridge::match_deposit(
        tx,
        &t.from,
        &t.to,
        &t.asset,
        t.amount.raw,
        &labels,
        ct_core::Confidence::Medium,
    );
    let BridgeOutcome::NotRecorded { reason } = &o else {
        panic!("{o:?}")
    };
    assert!(reason.contains("no deposit record"), "{reason}");
}

#[tokio::test]
async fn real_hop_deposits_are_paired_with_the_transfers_that_paid_them() {
    let rec = read_by_alchemy("al_read_bridges_hop", &HOP_DEPOSITS, &[]).await;
    assert_paired(&rec, &["hop-bridge"], &HOP_DEPOSITS);
    let rec = read_by_alchemy("al_read_bridges_hop_cctp", &HOP_CCTP_DEPOSITS, &[]).await;
    assert_paired(&rec, &["hop-bridge"], &HOP_CCTP_DEPOSITS);
}

/// Real deposits into Wormhole's token bridge (as `ct-providers`' reader tests, ADR-0033):
/// tokens of Ethereum's own, ether in whole units, with a part sent back, with a relayer fee,
/// WETH as a token, Wormhole-wrapped tokens, transfers with payload (direct and through a
/// relayer's contract), and one under an implementation not checked, whose record is not read.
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

#[tokio::test]
async fn wormhole_deposits_read_by_the_trace_agree_with_infura() {
    let rec = read_by_alchemy("al_read_bridges_wormhole", &WORMHOLE_TXS, &[]).await;
    let inf = infura("inf_bridges_wormhole");
    let mut read = 0;
    for h in WORMHOLE_TXS {
        let ours = rec.txs[h].bridge_deposits.as_ref().unwrap();
        let theirs = inf.tx(h, None).await.unwrap().unwrap().deposits.unwrap();
        assert_eq!(ours.len(), theirs.len(), "{h}");
        read += theirs.len();
    }
    assert_eq!(read, 12);
    let v = verify(&rec, &inf).await;
    assert!(about_deposits(&v).is_empty(), "{:#?}", v.findings);
    // Any part of what the record states, in Wormhole's terms or scaled, said otherwise is
    // wrong; so is a record the receipt does not make, or one left out.
    let wrapped = WORMHOLE_TXS[7];
    let with_payload = WORMHOLE_TXS[8];
    type Change = (&'static str, fn(&mut ct_core::BridgeDeposit));
    let changes: [Change; 12] = [
        (wrapped, |d| d.amount += 1),
        (wrapped, |d| d.fee.stated = None),
        (wrapped, |d| d.wormhole.as_mut().unwrap().sequence += 1),
        (wrapped, |d| d.wormhole.as_mut().unwrap().decimals += 1),
        (wrapped, |d| d.wormhole.as_mut().unwrap().origin = None),
        (wrapped, |d| d.wormhole.as_mut().unwrap().message_fee = None),
        (wrapped, |d| {
            d.to_chain.as_mut().unwrap().numbering = ct_core::ChainNumbering::Eip155
        }),
        (wrapped, |d| d.to_chain.as_mut().unwrap().id = 2),
        (wrapped, |d| d.relay = None),
        (with_payload, |d| {
            d.wormhole.as_mut().unwrap().payload.as_mut().unwrap().len += 1
        }),
        (with_payload, |d| {
            d.protocol = ct_core::BridgeProtocol::Wormhole
        }),
        (with_payload, |d| d.depositor = None),
    ];
    for (h, change) in changes {
        let mut bad = rec.clone();
        let d = bad
            .txs
            .get_mut(h)
            .unwrap()
            .bridge_deposits
            .as_mut()
            .unwrap();
        change(&mut d[0]);
        let v = verify(&bad, &inf).await;
        let f = about_deposits(&v);
        assert!(
            !f.is_empty() && f.iter().all(|f| f.severity == Severity::Mismatch),
            "{h}: {:#?}",
            v.findings
        );
    }
    // A record read twice: pairing counts records, so that is wrong too.
    let mut bad = rec.clone();
    let d = bad
        .txs
        .get_mut(wrapped)
        .unwrap()
        .bridge_deposits
        .as_mut()
        .unwrap();
    d.push(d[0].clone());
    let v = verify(&bad, &inf).await;
    let f = about_deposits(&v);
    assert!(
        f.len() == 1 && f[0].severity == Severity::Mismatch,
        "{:#?}",
        v.findings
    );
    assert!(f[0].detail.contains("2 times (source: 1)"), "{:#?}", f[0]);
    // The record under the implementation not checked, read as if it were.
    let mut bad = rec.clone();
    let mut d = rec.txs[wrapped].bridge_deposits.clone().unwrap().remove(0);
    d.index = 0;
    let under = WORMHOLE_TXS[12];
    bad.txs.get_mut(under).unwrap().bridge_deposits = Some(vec![d]);
    let v = verify(&bad, &inf).await;
    assert!(!about_deposits(&v).is_empty(), "{:#?}", v.findings);
}

/// The trace pairs each real Wormhole record with the transfer that paid it: a token's by its
/// amount (or its caller, for a record naming it), ether by the token bridge's split of it.
#[tokio::test]
async fn real_wormhole_deposits_are_paired_with_the_transfers_that_paid_them() {
    use ct_trace::account::BridgeOutcome;
    let rec = read_by_alchemy("al_read_bridges_wormhole", &WORMHOLE_TXS, &[]).await;
    let labels = pack_labels(&["wormhole"]);
    let bridge = Address::parse(
        Chain::Ethereum,
        "0x3ee18b2214aff97000d974cf647e7c347e8fa585",
    )
    .unwrap();
    let weth = Address::parse(Chain::Ethereum, WETH).unwrap();
    let (mut paired, mut split) = (0, 0);
    for h in WORMHOLE_TXS {
        let tx = &rec.txs[h];
        for d in tx.bridge_deposits.as_ref().unwrap() {
            let k = d.amount + d.fee.stated.unwrap_or(0);
            let paying: Vec<&ct_core::Transfer> = tx
                .transfers
                .iter()
                .filter(|t| {
                    // WETH's credit of the bridge's own wrap is not a payment into it.
                    t.to == bridge
                        && t.from != weth
                        && ((t.asset.contract == d.token && t.amount.raw == k)
                            || (d.token.as_ref() == Some(&weth)
                                && t.asset.contract.is_none()
                                && t.amount.raw - t.amount.raw % 10_000_000_000 == k))
                })
                .collect();
            assert_eq!(paying.len(), 1, "{h}: {d:?}");
            let t = paying[0];
            let o = ct_trace::account::bridge::match_deposit(
                tx,
                &t.from,
                &t.to,
                &t.asset,
                t.amount.raw,
                &labels,
                ct_core::Confidence::Medium,
            );
            let BridgeOutcome::Recorded { deposit, wrap, .. } = &o else {
                panic!("{h}: {t:?}: {o:?}")
            };
            assert_eq!(**deposit, *d, "{h}");
            assert_eq!(wrap.is_some(), t.asset.contract.is_none(), "{h}");
            paired += 1;
            split += usize::from(wrap.as_ref().is_some_and(|w| w.returned.is_some()));
        }
    }
    assert_eq!((paired, split), (12, 2));
}
