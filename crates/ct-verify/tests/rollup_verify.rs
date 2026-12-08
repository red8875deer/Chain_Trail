//! Arbitrum One, OP Mainnet and Base traces read from Alchemy, checked against Infura's node
//! for the same chain (ADR-0026): transactions against its own transaction, receipt and block
//! (OP Stack deposits' mints, Arbitrum deposits, the L1 data fee), native histories by balance
//! and nonce, counting the ether the reader found by the balance but no list showed. Real
//! answers saved; Infura's key (in its URL) replaced by `<key>`, Alchemy's (in a header)
//! never saved.
//!
//! Record missing answers once with real keys (one test at a time):
//! `CT_RECORD_FIXTURES=1 CT_ALCHEMY_KEY=… CT_INFURA_KEY=… cargo test -p ct-verify --test rollup_verify -- --test-threads=1`

use ct_core::{Chain, TransferKind};
use ct_providers::network::{self, Network};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::eth::{EthRpc, infura_host};
use ct_verify::account::{FactSource, verify_account_recording};
use ct_verify::{Severity, Verification};

mod common;
use common::{Fixtures, INFURA_TEST_KEY, Redacted, env_or, read_by_alchemy_on};

/// A Base account that brought ether from Ethereum through the portal to itself (OP Stack
/// deposits: a mint, then a transfer to itself), and spent it.
const BASE_DEPOSITOR: &str = "0x25fae81c1808d6db9a2c3377da110c85e4a04999";
/// Its first deposit transaction on Base: 0.008 ether minted to it, sent to itself.
const BASE_DEPOSIT: &str = "0xfbe604d8b2a2b796ce0a8ec1d1490bd31ffff3ee571159209a25d6ed70a96656";
/// An OP Mainnet account whose ether came mostly through contracts, which Alchemy does not
/// list on OP Mainnet: its history carries unlisted ether.
const OP_ACCOUNT: &str = "0xdc72cbcb44dcbeca444d4db1d7f4d9e47cdd188e";
/// One of its transactions: a plain ether payment with an L1 data fee.
const OP_PAYMENT: &str = "0x31060aae302840cba4f3bdd81d0c2334f17d4001f375a06d24df8cb9dc370955";
/// An Arbitrum One ether deposit (type 0x64): 46.29 ether to 0x4f00…bbdb.
const ARB_DEPOSIT: &str = "0xee58e3272c4d48dfddce05cdeb52ec494c610dac36abc1456562435d6726da1e";
const ARB_RECIPIENT: &str = "0x4f005478cc52b5f7c07502867d3c1c3ef808bbdb";

fn infura(chain: Chain, set: &str) -> EthRpc {
    let key = env_or("CT_INFURA_KEY", INFURA_TEST_KEY);
    let t = Redacted {
        inner: Fixtures::open(set),
        secret: key.clone(),
    };
    let base = format!("https://{}/v3/", infura_host(chain).unwrap());
    EthRpc::infura_with(base, key, std::sync::Arc::new(t)).on_chain(chain)
}

async fn verify(rec: &AccountRecording, s: &dyn FactSource) -> Verification {
    let sources: [&dyn FactSource; 1] = [s];
    verify_account_recording(rec, &sources, 0, &mut |_| {}).await
}

async fn read(net: Network, set: &str, hashes: &[&str], history: &str) -> AccountRecording {
    read_by_alchemy_on(net, set, hashes, &[(history, None)]).await
}

#[tokio::test]
async fn an_op_stack_deposit_and_its_history_agree_with_infura() {
    let rec = read(
        network::BASE,
        "al_read_base_deposits",
        &[BASE_DEPOSIT],
        BASE_DEPOSITOR,
    )
    .await;
    assert_eq!(rec.chain, Some(Chain::Base));
    let inf = infura(Chain::Base, "inf_base_deposits");
    assert_eq!(inf.name(), "base-mainnet.infura.io");
    // Infura sees the mint as the deposit's first move, to its sender, and no fee.
    let f = inf.tx(BASE_DEPOSIT, None).await.unwrap().unwrap();
    assert_eq!(f.fee, Some(0));
    let mint = &f.moves[0];
    assert_eq!(
        (mint.kind, mint.from.as_str(), mint.to.as_str()),
        (
            TransferKind::Internal,
            "0x0000000000000000000000000000000000000000",
            BASE_DEPOSITOR
        )
    );
    assert_eq!(mint.amount, 8_000_000_000_000_000);
    let v = verify(&rec, &inf).await;
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
    assert_eq!(v.histories.agreed, 1);

    // A mint the reader did not record: the history lacks it.
    let mut short = rec.clone();
    for p in short.history.values_mut() {
        p.transfers
            .retain(|t| !(t.tx_hash == BASE_DEPOSIT && t.kind == TransferKind::Internal));
    }
    let v = verify(&short, &inf).await;
    assert!(v.count(Severity::Mismatch) > 0, "{:#?}", v.findings);
}

#[tokio::test]
async fn unlisted_ether_the_reader_recorded_is_counted_by_the_balance_check() {
    let rec = read(
        network::OPTIMISM,
        "al_read_op_unlisted",
        &[OP_PAYMENT],
        OP_ACCOUNT,
    )
    .await;
    assert!(rec.history.values().any(|p| !p.unlisted.is_empty()));
    let inf = infura(Chain::Optimism, "inf_op_unlisted");
    // The fee with the L1 data fee, as the reader worked it out.
    let f = inf.tx(OP_PAYMENT, None).await.unwrap().unwrap();
    assert_eq!(f.fee, Some(rec.txs[OP_PAYMENT].fee));
    let v = verify(&rec, &inf).await;
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
    assert_eq!(v.histories.agreed, 1);

    // Without the unlisted ether the reader reported, the balance no longer agrees: a stated
    // gap, never "wrong".
    let mut short = rec.clone();
    for p in short.history.values_mut() {
        p.unlisted.clear();
    }
    let v = verify(&short, &inf).await;
    assert_eq!(v.histories.unverified, 1, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert!(
        v.findings.iter().any(|f| f
            .detail
            .contains("not confirmed by optimism-mainnet.infura.io")),
        "{:#?}",
        v.findings
    );
}

#[tokio::test]
async fn an_arbitrum_deposit_and_its_recipient_agree_with_infura() {
    let rec = read(
        network::ARBITRUM,
        "al_read_arb_deposit",
        &[ARB_DEPOSIT],
        ARB_RECIPIENT,
    )
    .await;
    let inf = infura(Chain::Arbitrum, "inf_arb_deposit");
    let f = inf.tx(ARB_DEPOSIT, None).await.unwrap().unwrap();
    assert_eq!(f.fee, Some(0));
    assert_eq!(f.deposits, None);
    let v = verify(&rec, &inf).await;
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
}

/// Bridge arrivals read by the app's readers: the deposits from Ethereum's receipts, the
/// arrivals from the rollups they went to.
async fn arrivals(hashes: &[&str]) -> Vec<ct_core::BridgeArrival> {
    use ct_providers::AccountProvider;
    let eth = common::alchemy_reader("al_read_arrival_deposits");
    let mut out = Vec::new();
    for h in hashes {
        let tx = eth.tx(h).await.unwrap();
        let d = tx.bridge_deposits.unwrap().remove(0);
        let chain = d.arrival.as_ref().unwrap().chain;
        let set = format!("al_read_arrival_{}", chain.as_str());
        let reader = common::alchemy_reader_on(Network::of(chain).unwrap(), &set);
        match reader.arrival(&d).await.unwrap() {
            ct_core::ArrivalOutcome::Arrived(a) => out.push(a),
            o => panic!("{h}: {o:?}"),
        }
    }
    out
}

/// The arrivals of `rec` checked against `sources`, alone.
async fn check(rec: &AccountRecording, sources: &[&dyn FactSource]) -> Verification {
    let empty = AccountRecording {
        tip_height: Some(1),
        ..Default::default()
    };
    let mut v = verify(&empty, sources[0]).await;
    ct_verify::account::verify_arrivals(rec, sources, &mut v).await;
    v
}

#[tokio::test]
async fn bridge_arrivals_are_checked_on_each_rollup() {
    let rec = AccountRecording {
        chain: Some(Chain::Ethereum),
        arrivals: arrivals(&[
            // OP Mainnet's standard bridge (a delivery event), Base's portal (the transaction
            // itself), Arbitrum's inbox.
            "0x1663b720bfc6f4ea87c68b69c4b6e899ebfb586a9ff91126fe69283b6359cddd",
            "0x97650793dc509a9049061aaaf2fcb7133a8f12007cad2011f6f1d00bb9462fd2",
            "0x6ee7309de9a4a500abaf63fde963c23362ab6bc8f419776e4c0f4d3d48e78ec1",
        ])
        .await,
        ..Default::default()
    };
    assert_eq!(rec.arrivals.len(), 3);
    let op = infura(Chain::Optimism, "inf_arrival_op");
    let base = infura(Chain::Base, "inf_arrival_base");
    let arb = infura(Chain::Arbitrum, "inf_arrival_arb");
    let sources: [&dyn FactSource; 3] = [&op, &base, &arb];
    let v = check(&rec, &sources).await;
    assert_eq!(v.transactions.agreed, 3, "{:#?} {:?}", v.findings, v.gaps);
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);

    // Another recipient or amount than the chain shows: wrong.
    let mut changed = rec.clone();
    changed.arrivals[0].amount += 1;
    changed.arrivals[1].recipient =
        ct_core::Address::parse(Chain::Base, "0x3a6a724595184dda4be69db1ce726f2ac3d66b87").unwrap();
    let v = check(&changed, &sources).await;
    assert_eq!(v.count(Severity::Mismatch), 2, "{:#?}", v.findings);

    // Without a source for the chain: a gap, never passed.
    let v = check(&rec, &[&op]).await;
    assert!(!v.passed());
    assert!(v.gaps.iter().any(|g| g.contains("Base")), "{:?}", v.gaps);
}
