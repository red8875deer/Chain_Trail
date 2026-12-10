//! Engine bugs found by the account reference implementation (ADR-0035 A.8): each test is the
//! smallest graph on which the engine contradicted `docs/TRACING.md`.

use ct_trace::account::testing::{MemoryAccount, atx, eth, hash, token};
use ct_trace::account::{
    AccountSeed, AccountTraceConfig, AccountTraceReport, AllocationRule, trace_account,
};
use ct_trace::{Direction, LeadKind, NoLabels, StopReason};

async fn run(
    p: &MemoryAccount,
    seed: AccountSeed,
    config: AccountTraceConfig,
) -> AccountTraceReport {
    let r = trace_account(p, &NoLabels, seed, config, &mut |_| {})
        .await
        .expect("trace runs");
    assert_eq!(
        r.accounted(),
        r.seed_amount + r.stats.over_allocated,
        "accounting: {r:#?}"
    );
    r
}

/// Block time of block `n` in [`atx`]'s transactions.
fn block_time(n: u64) -> u64 {
    1_700_000_000 + n * 12
}

/// D1 (§4.5 rule 9): traced funds that reach a key after it ended are added to its lead, which
/// is recomputed the same way: its route stays, but its time is again the earliest of all
/// the traced funds that reached it, including the later ones.
///
/// Backward from B: A pays B 100 and C pays B 40 in the seed transaction (block 101); A paid C
/// 50 in block 100. A's history cannot be read, so A ends "data error" at its first step with
/// block 101's time. C's history then traces its 40 back to A's payment in block 100, which
/// joins A's ended lead: the lead holds 140 and the earliest of its funds left A in block 100.
#[tokio::test]
async fn an_ended_leads_time_is_the_earliest_also_after_later_funds_reach_it() {
    let tok = token(500);
    let (a, b, c) = (eth(10), eth(11), eth(12));
    let p = MemoryAccount::new([
        atx(1, 100, 0, &a, 0, &[(a.clone(), c.clone(), tok.clone(), 50)]),
        atx(
            2,
            101,
            0,
            &a,
            0,
            &[
                (a.clone(), b.clone(), tok.clone(), 100),
                (c.clone(), b.clone(), tok.clone(), 40),
            ],
        ),
    ])
    .with_failing(&a);
    let r = run(
        &p,
        AccountSeed {
            tx_hash: hash(2),
            to: b,
            token: Some(eth(500)),
        },
        AccountTraceConfig {
            direction: Direction::Backward,
            max_hops: 2,
            max_addresses: 8,
            max_history: 20,
            min_amount: None,
            rule: AllocationRule::ProRata,
            check_addresses: false,
            ..AccountTraceConfig::default()
        },
    )
    .await;
    let lead = r
        .leads
        .iter()
        .find(|l| l.address == Some(a.clone()))
        .expect("A's lead");
    assert!(
        matches!(
            &lead.kind,
            LeadKind::Unexplored {
                stop: StopReason::Error(_)
            }
        ),
        "{lead:#?}"
    );
    assert_eq!(lead.amount, 140, "{lead:#?}");
    // The route is unchanged: the seed transfer's (no hop, the seed transaction).
    assert_eq!(lead.hops, 0, "{lead:#?}");
    assert_eq!(lead.tx_hash.as_deref(), Some(hash(2).as_str()), "{lead:#?}");
    assert_eq!(lead.path, vec![hash(2)], "{lead:#?}");
    // Its time is the earliest of all its funds: A's payment to C in block 100.
    assert_eq!(lead.first_time, Some(block_time(100)), "{lead:#?}");
}

/// D2 (§4.5 rule 1): a seed transaction in no block has moved nothing yet and can still be
/// replaced or dropped; its transfers have no position in the chain and no time. It is refused
/// also without an as-of block, and the refusal says it is not confirmed (not that it failed).
///
/// Forward from S: F pays S 100 in a transaction in no block; S paid Z 60 in block 101. Traced,
/// the 60 S paid in block 101 would be shown reaching Z as part of funds S had not received.
#[tokio::test]
async fn an_unconfirmed_seed_is_refused_also_without_an_as_of_block() {
    let tok = token(500);
    let (f, s, z) = (eth(15), eth(5), eth(42));
    let mut pending = atx(
        1,
        100,
        0,
        &f,
        0,
        &[(f.clone(), s.clone(), tok.clone(), 100)],
    );
    pending.block = None;
    let paid = atx(2, 101, 0, &s, 0, &[(s.clone(), z.clone(), tok.clone(), 60)]);
    let config = AccountTraceConfig {
        direction: Direction::Forward,
        max_hops: 3,
        max_addresses: 8,
        max_history: 20,
        min_amount: None,
        rule: AllocationRule::ProRata,
        check_addresses: false,
        ..AccountTraceConfig::default()
    };
    let seed = AccountSeed {
        tx_hash: hash(1),
        to: s.clone(),
        token: Some(eth(500)),
    };
    // As the test data gives it (transfers listed though in no block), and as the data sources
    // give a transaction not mined yet (not succeeded, nothing moved).
    let mut as_sources_give = pending.clone();
    as_sources_give.success = false;
    as_sources_give.transfers.clear();
    for tx in [pending, as_sources_give] {
        let p = MemoryAccount::new([tx, paid.clone()]);
        let e = trace_account(&p, &NoLabels, seed.clone(), config.clone(), &mut |_| {})
            .await
            .expect_err("an unconfirmed seed is refused");
        assert!(
            matches!(e, ct_providers::ProviderError::InvalidInput(_)),
            "{e}"
        );
        assert!(e.to_string().contains("not confirmed"), "{e}");
    }
}

/// D3 (§4.5 rule 6): a hop-limit lead holds exactly the key's traced inflows at the hop limit,
/// and its route is that of the one with the fewest hops among those it holds at each update.
/// When the inflow whose route it took leaves the hop limit (a shorter route reached the same
/// transfer, which is then followed), the lead takes the route of an inflow it still holds: it
/// must not name a transaction whose funds were followed.
///
/// Forward from S, FIFO, hop limit 4: S pays A 800, W 400 and K 500; A pays B 800, W pays X 400,
/// B pays X 800, then X pays K 700 and 100. Traced first through A and B (3 hops), X's payments
/// carry 300 and 100 at the hop limit: K's hop-limit lead is made with the 700 payment's route.
/// Once W's payment is traced, X's 700 payment carries W's 400 too and reaches K by a route of
/// 3 hops: it is followed, and the lead holds only the 100 payment, whose route it now shows.
#[tokio::test]
async fn a_hop_limit_lead_takes_the_route_of_an_inflow_it_still_holds() {
    let tok = token(500);
    let (f, s, a, b, w, x, k) = (eth(15), eth(5), eth(10), eth(11), eth(3), eth(16), eth(28));
    let pay = |n: u32, block: u64, from: &ct_core::Address, to: &ct_core::Address, amount| {
        atx(
            n,
            block,
            0,
            from,
            0,
            &[(from.clone(), to.clone(), tok.clone(), amount)],
        )
    };
    let p = MemoryAccount::new([
        pay(1, 100, &f, &s, 1_800),
        pay(2, 101, &s, &a, 800),
        pay(3, 102, &s, &w, 400),
        pay(4, 103, &s, &k, 500),
        pay(5, 104, &a, &b, 800),
        pay(6, 105, &w, &x, 400),
        pay(7, 106, &b, &x, 800),
        pay(8, 107, &x, &k, 700),
        pay(9, 108, &x, &k, 100),
    ]);
    let r = run(
        &p,
        AccountSeed {
            tx_hash: hash(1),
            to: s,
            token: Some(eth(500)),
        },
        AccountTraceConfig {
            direction: Direction::Forward,
            max_hops: 4,
            max_addresses: 8,
            max_history: 20,
            min_amount: None,
            rule: AllocationRule::Fifo,
            check_addresses: false,
            ..AccountTraceConfig::default()
        },
    )
    .await;
    // X's 700 payment carries traced funds in full, the last of them by W's route (3 hops).
    let paid: u128 = r
        .flows
        .iter()
        .filter(|fl| fl.tx_hash == hash(8))
        .map(|fl| fl.amount)
        .sum();
    assert_eq!(paid, 700, "{r:#?}");
    assert!(
        r.flows
            .iter()
            .any(|fl| fl.tx_hash == hash(8) && fl.hop == 3),
        "{r:#?}"
    );
    let lead = r
        .leads
        .iter()
        .find(|l| {
            l.address == Some(k.clone())
                && matches!(
                    l.kind,
                    LeadKind::Unexplored {
                        stop: StopReason::HopLimit
                    }
                )
        })
        .expect("K's hop-limit lead");
    assert_eq!(lead.amount, 100, "{lead:#?}");
    // The route of the 100 payment, the only inflow it holds: not the followed 700 payment's.
    assert_eq!(lead.tx_hash.as_deref(), Some(hash(9).as_str()), "{lead:#?}");
    assert_eq!(
        lead.path,
        vec![hash(1), hash(2), hash(5), hash(7), hash(9)],
        "{lead:#?}"
    );
    assert_eq!(lead.hops, 4, "{lead:#?}");
    assert_eq!(lead.via, Some(x.clone()), "{lead:#?}");
    assert_eq!(lead.first_time, Some(block_time(108)), "{lead:#?}");
}
