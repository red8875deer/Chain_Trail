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
