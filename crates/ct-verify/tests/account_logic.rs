//! The whole-history and activity checks of the account verifier, on a scripted source
//! (no network): what each outcome means, independent of any one source's format.

use async_trait::async_trait;
use ct_core::{AccountSummary, Address, Amount, Asset, Chain, HistoryPage, Transfer, TransferKind};
use ct_providers::{ProviderError, Result};
use ct_trace::account::testing::AccountRecording;
use ct_verify::account::{
    Activity, FactSource, HistoryFacts, Listed, Move, Sees, Span, TxFacts, verify_account_recording,
};
use ct_verify::{Severity, Verification};

const A: &str = "0x00000000000000000000000000000000000000a1";
const B: &str = "0x00000000000000000000000000000000000000b2";
const C: &str = "0x00000000000000000000000000000000000000c3";
const TOKEN: &str = "0x00000000000000000000000000000000000000ee";

fn addr(s: &str) -> Address {
    Address::parse(Chain::Ethereum, s).unwrap()
}

fn h(n: u8) -> String {
    format!("0x{}", format!("{n:02x}").repeat(32))
}

fn transfer(n: u8, from: &str, to: &str, amount: u128, block: u64) -> Transfer {
    Transfer {
        tx_hash: h(n),
        index: n as u32,
        block_height: block,
        tx_index: 1,
        time: 1_700_000_000 + block,
        from: addr(from),
        to: addr(to),
        asset: Asset {
            chain: Chain::Ethereum,
            symbol: "TOK".into(),
            decimals: 6,
            contract: Some(addr(TOKEN)),
        },
        amount: Amount {
            raw: amount,
            decimals: 6,
        },
        kind: TransferKind::Token,
    }
}

fn moved(t: &Transfer) -> Move {
    Move {
        kind: t.kind,
        from: t.from.to_string(),
        to: t.to.to_string(),
        token: t.asset.contract.as_ref().map(|c| c.to_string()),
        amount: t.amount.raw,
        optional: false,
    }
}

/// A's history of TOK, read from its first movement to its end: B pays A, A pays C.
fn recording(tip: Option<u64>, tx_count: u64) -> AccountRecording {
    let mut rec = AccountRecording {
        chain: Some(Chain::Ethereum),
        tip_height: tip,
        ..Default::default()
    };
    rec.history.insert(
        format!("{A}|{TOKEN}|"),
        HistoryPage {
            transfers: vec![transfer(1, B, A, 500, 100), transfer(2, A, C, 300, 110)],
            fees: Vec::new(),
            next: None,
        },
    );
    rec.accounts.insert(
        A.into(),
        AccountSummary {
            address: addr(A),
            is_contract: false,
            contract_name: None,
            tx_count,
            token_transfer_count: 2,
            balance: 0,
            first_seen: None,
            last_seen: None,
        },
    );
    rec
}

/// A source that sees the chain as scripted: these transactions, this list of A's history,
/// these counts (`None`: it cannot list or count).
struct Scripted {
    txs: Vec<Transfer>,
    listed: Option<Vec<Transfer>>,
    activity: Option<u64>,
}

#[async_trait]
impl FactSource for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }
    fn chain(&self) -> Chain {
        Chain::Ethereum
    }
    async fn tx(&self, hash: &str, _: Option<u64>) -> Result<Option<TxFacts>> {
        let moves: Vec<Move> = self
            .txs
            .iter()
            .filter(|t| t.tx_hash == hash)
            .map(moved)
            .collect();
        let Some(t) = self.txs.iter().find(|t| t.tx_hash == hash) else {
            return Ok(None);
        };
        Ok(Some(TxFacts {
            block_height: t.block_height,
            time: Some(t.time),
            tx_index: Some(1),
            success: true,
            from: Some(t.from.to_string()),
            fee: None,
            moves,
            sees: Sees {
                native: true,
                internal: false,
                token: true,
            },
        }))
    }
    async fn is_contract(&self, _: &str) -> Result<bool> {
        Ok(false)
    }
    async fn history(
        &self,
        address: &str,
        token: Option<&str>,
        span: Span,
    ) -> Result<HistoryFacts> {
        let Some(list) = &self.listed else {
            return Err(ProviderError::Unsupported("scripted: histories".into()));
        };
        if (address, token) != (A, Some(TOKEN)) {
            return Err(ProviderError::Unsupported(
                "scripted: only A's history".into(),
            ));
        }
        Ok(HistoryFacts {
            moves: list
                .iter()
                .filter(|t| (span.from_block..=span.to_block).contains(&t.block_height))
                .map(|t| Listed {
                    tx_hash: t.tx_hash.clone(),
                    block: t.block_height,
                    m: moved(t),
                })
                .collect(),
            fees: Vec::new(),
            sees: Sees {
                native: true,
                internal: false,
                token: true,
            },
            sees_fees: false,
        })
    }
    async fn activity_at_least(&self, _: &str, kind: Activity, n: u64, _: u64) -> Result<bool> {
        match (self.activity, kind) {
            (None, _) => Err(ProviderError::Unsupported("scripted: counts".into())),
            (Some(c), Activity::Transactions) => Ok(c >= n),
            (Some(_), Activity::TokenTransfers) => Ok(2 >= n),
        }
    }
}

async fn verify(rec: &AccountRecording, s: &Scripted) -> Verification {
    let sources: [&dyn FactSource; 1] = [s];
    verify_account_recording(rec, &sources, 0, &mut |_| {}).await
}

fn chain() -> Vec<Transfer> {
    vec![transfer(1, B, A, 500, 100), transfer(2, A, C, 300, 110)]
}

#[tokio::test]
async fn a_complete_history_and_matching_counts_pass() {
    let s = Scripted {
        txs: chain(),
        listed: Some(chain()),
        activity: Some(12),
    };
    let v = verify(&recording(Some(200), 12), &s).await;
    assert!(v.passed(), "{:#?} {:?}", v.findings, v.gaps);
    assert_eq!(v.histories.agreed, 1);
    assert_eq!(v.addresses.agreed, 1);
}

#[tokio::test]
async fn a_transfer_the_history_lacks_is_wrong_when_its_transaction_confirms_it() {
    // A also received 40 TOK in a transaction the trace never saw: its replay starts short.
    let unseen = transfer(3, C, A, 40, 150);
    let mut on_chain = chain();
    on_chain.push(unseen.clone());
    let s = Scripted {
        txs: on_chain.clone(),
        listed: Some(on_chain),
        activity: Some(12),
    };
    let v = verify(&recording(Some(200), 12), &s).await;
    assert_eq!(v.histories.mismatched, 1, "{:#?}", v.findings);
    let f = v
        .findings
        .iter()
        .find(|f| f.severity == Severity::Mismatch)
        .unwrap();
    assert_eq!(f.subject, A);
    assert!(
        f.detail.contains("lacks") && f.detail.contains(&h(3)),
        "{}",
        f.detail
    );

    // Listed, but its transaction does not show it: not verified, not wrong.
    let s = Scripted {
        txs: chain(),
        listed: Some(vec![chain()[0].clone(), chain()[1].clone(), unseen]),
        activity: Some(12),
    };
    let v = verify(&recording(Some(200), 12), &s).await;
    assert_eq!(v.histories.unverified, 1, "{:#?}", v.findings);
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
}

#[tokio::test]
async fn a_history_read_to_its_end_is_checked_up_to_the_tip_only() {
    // A movement after the trace's tip is not something the trace could have seen.
    let later = transfer(4, C, A, 7, 250);
    let mut listed = chain();
    listed.push(later.clone());
    let mut txs = chain();
    txs.push(later);
    let s = Scripted {
        txs,
        listed: Some(listed),
        activity: Some(12),
    };
    let v = verify(&recording(Some(200), 12), &s).await;
    assert!(v.passed(), "{:#?}", v.findings);
}

#[tokio::test]
async fn a_busy_wallet_band_the_counts_do_not_support_is_not_verified() {
    // Recorded 1,500 transactions (busy, Medium); the second source counts fewer than 1,000
    // up to the tip.
    let s = Scripted {
        txs: chain(),
        listed: Some(chain()),
        activity: Some(900),
    };
    let v = verify(&recording(Some(200), 1_500), &s).await;
    assert_eq!(v.addresses.unverified, 1, "{:#?}", v.findings);
    assert!(
        v.findings[0].detail.contains("busy wallet, Medium"),
        "{:#?}",
        v.findings
    );
    // Both put it in the same band: confirmed.
    let s = Scripted {
        txs: chain(),
        listed: Some(chain()),
        activity: Some(2_000),
    };
    let v = verify(&recording(Some(200), 1_500), &s).await;
    assert_eq!(v.addresses.agreed, 1, "{:#?}", v.findings);
}

#[tokio::test]
async fn kinds_no_source_can_check_stay_gaps() {
    let s = Scripted {
        txs: chain(),
        listed: None,
        activity: None,
    };
    let v = verify(&recording(Some(200), 12), &s).await;
    assert!(!v.passed());
    assert!(
        v.gaps.iter().any(|g| g.contains("whole histories")),
        "{:?}",
        v.gaps
    );
    assert!(
        v.gaps.iter().any(|g| g.contains("activity counts")),
        "{:?}",
        v.gaps
    );
    // Without a recorded tip, what was checked stops at the highest block it holds.
    let s = Scripted {
        txs: chain(),
        listed: Some(chain()),
        activity: Some(12),
    };
    let v = verify(&recording(None, 12), &s).await;
    assert!(
        v.gaps.iter().any(|g| g.contains("no chain tip")),
        "{:?}",
        v.gaps
    );
}

#[tokio::test]
async fn a_history_is_never_checked_against_the_source_it_was_read_from() {
    let s = Scripted {
        txs: chain(),
        listed: Some(chain()),
        activity: Some(12),
    };
    let mut rec = recording(Some(200), 12);
    rec.history_source = Some("scripted".into());
    let v = verify(&rec, &s).await;
    assert_eq!(v.histories.checked, 0, "{:#?}", v.findings);
    assert!(
        v.gaps.iter().any(|g| g.contains("whole histories")),
        "{:?}",
        v.gaps
    );
    // Read elsewhere (and recordings that do not say: Blockscout's): checked.
    rec.history_source = Some("api.etherscan.io".into());
    assert_eq!(verify(&rec, &s).await.histories.agreed, 1);
    rec.history_source = None;
    assert_eq!(verify(&rec, &s).await.histories.agreed, 1);
}

#[tokio::test]
async fn a_history_no_source_lists_is_a_gap_even_when_others_are_checked() {
    let s = Scripted {
        txs: chain(),
        listed: Some(chain()),
        activity: Some(12),
    };
    let mut rec = recording(Some(200), 12);
    // C's history of TOK was read too; no source here can list it.
    rec.history.insert(
        format!("{C}|{TOKEN}|"),
        HistoryPage {
            transfers: vec![transfer(2, A, C, 300, 110)],
            fees: Vec::new(),
            next: None,
        },
    );
    let v = verify(&rec, &s).await;
    assert_eq!(v.histories.agreed, 1);
    assert!(!v.passed());
    assert!(
        v.gaps
            .iter()
            .any(|g| g.starts_with("1 of 2 whole histories not checked") && g.contains(C)),
        "{:?}",
        v.gaps
    );
}

#[tokio::test]
async fn a_transfer_numbered_differently_by_two_sources_is_one_transfer() {
    let s = Scripted {
        txs: chain(),
        listed: Some(chain()),
        activity: Some(12),
    };
    let mut rec = recording(Some(200), 12);
    // B's history (another source's numbering): B pays A, position 9 instead of 1.
    let mut renumbered = transfer(1, B, A, 500, 100);
    renumbered.index = 9;
    rec.history.insert(
        format!("{B}|{TOKEN}|"),
        HistoryPage {
            transfers: vec![renumbered],
            fees: Vec::new(),
            next: None,
        },
    );
    let v = verify(&rec, &s).await;
    assert_eq!(v.count(Severity::Mismatch), 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.agreed, 2, "{:#?}", v.findings);

    // Two identical transfers in one transaction are two: a source showing one is wrong.
    let mut rec = recording(Some(200), 12);
    let twice = rec.history.get_mut(&format!("{A}|{TOKEN}|")).unwrap();
    let mut second = transfer(2, A, C, 300, 110);
    second.index = 7;
    twice.transfers.push(second);
    let v = verify(&rec, &s).await;
    assert!(
        v.findings
            .iter()
            .any(|f| f.severity == Severity::Mismatch && f.subject == h(2)),
        "{:#?}",
        v.findings
    );
}

/// `Scripted` under another name, possibly known to be wrong on some facts.
struct Named {
    inner: Scripted,
    name: &'static str,
    may_be_wrong: bool,
}

#[async_trait]
impl FactSource for Named {
    fn name(&self) -> &str {
        self.name
    }
    fn chain(&self) -> Chain {
        Chain::Ethereum
    }
    fn may_be_wrong(&self) -> bool {
        self.may_be_wrong
    }
    async fn tx(&self, hash: &str, b: Option<u64>) -> Result<Option<TxFacts>> {
        self.inner.tx(hash, b).await
    }
    async fn is_contract(&self, a: &str) -> Result<bool> {
        self.inner.is_contract(a).await
    }
    async fn history(&self, a: &str, t: Option<&str>, span: Span) -> Result<HistoryFacts> {
        self.inner.history(a, t, span).await
    }
    async fn activity_at_least(&self, a: &str, k: Activity, n: u64, to: u64) -> Result<bool> {
        self.inner.activity_at_least(a, k, n, to).await
    }
}

#[tokio::test]
async fn transactions_and_address_facts_are_never_checked_against_the_source_they_came_from() {
    let s = Scripted {
        txs: chain(),
        listed: Some(chain()),
        activity: Some(12),
    };
    let mut rec = recording(Some(200), 12);
    rec.tx_source = Some("scripted".into());
    let v = verify(&rec, &s).await;
    assert!(!v.passed());
    assert_eq!(v.transactions.agreed, 0, "{:#?}", v.findings);
    assert_eq!(v.addresses.agreed, 0, "{:#?}", v.findings);
    // Histories come from elsewhere here: still checked against it.
    assert_eq!(v.histories.agreed, 1);
    // Read elsewhere: checked.
    rec.tx_source = Some("api.etherscan.io".into());
    assert!(verify(&rec, &s).await.passed());
}

#[tokio::test]
async fn a_source_known_to_be_wrong_cannot_alone_call_a_fact_wrong() {
    let lacking = |may_be_wrong| Named {
        // Knows the first transaction only.
        inner: Scripted {
            txs: vec![transfer(1, B, A, 500, 100)],
            listed: Some(chain()),
            activity: Some(12),
        },
        name: "index",
        may_be_wrong,
    };
    let rec = recording(Some(200), 12);
    let check = async |s: &Named| {
        let sources: [&dyn FactSource; 1] = [s];
        verify_account_recording(&rec, &sources, 0, &mut |_| {}).await
    };
    let v = check(&lacking(false)).await;
    assert_eq!(v.transactions.mismatched, 1, "{:#?}", v.findings);
    let v = check(&lacking(true)).await;
    assert_eq!(v.transactions.mismatched, 0, "{:#?}", v.findings);
    assert_eq!(v.transactions.unverified, 1);
    assert!(!v.passed());
    assert!(
        v.findings
            .iter()
            .any(|f| f.severity == Severity::Unverified && f.detail.contains("known to be wrong")),
        "{:#?}",
        v.findings
    );
}
