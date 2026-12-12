//! Account-chain trace engine (ADR-0012) on in-memory data.

use ct_core::{Claim, Confidence, EntityCategory, Label};
use ct_trace::account::testing::{MemoryAccount, atx, eth, ether, hash, token};
use ct_trace::account::{
    AccountFlowRole, AccountSeed, AccountTraceConfig, AccountTraceReport, AllocationRule,
    trace_account,
};
use ct_trace::{Direction, LeadKind, MemoryLabels, NoLabels, StopReason};

const ETH: u128 = 1_000_000_000_000_000_000;

fn tok() -> ct_core::Asset {
    token(500)
}

async fn run_with(
    p: &MemoryAccount,
    labels: &dyn ct_trace::LabelLookup,
    seed: AccountSeed,
    config: AccountTraceConfig,
) -> AccountTraceReport {
    let r = trace_account(p, labels, seed, config, &mut |_| {})
        .await
        .expect("trace runs");
    if r.config.rule.conserves() {
        assert_eq!(
            r.accounted(),
            r.seed_amount + r.stats.over_allocated,
            "accounting: {r:#?}"
        );
    }
    no_allocation_is_a_fact(&r);
    r
}

/// An amount is an on-chain fact only when it is traced funds whatever the rule (TRACING.md
/// §5): a flow without a mixing point, and funds at rest or not followed that are a fact,
/// carry their whole amount as `certain`.
fn no_allocation_is_a_fact(r: &AccountTraceReport) {
    for f in &r.flows {
        assert!(
            f.mixed_in.is_some() || f.certain == f.amount,
            "a flow with an uncertain amount and no mixing point: {f:#?}"
        );
        // A part of a transfer is never more than the transfer (TRACING.md §4.5).
        assert!(
            f.amount <= f.transfer_amount && f.certain <= f.transfer_amount,
            "a flow above its transfer: {f:#?}"
        );
    }
    for l in &r.leads {
        if matches!(l.kind, LeadKind::AtRest | LeadKind::Unexplored { .. })
            && l.claim == Claim::Fact
        {
            assert_eq!(l.certain, l.amount, "an allocation as a fact: {l:#?}");
        }
    }
}

async fn run(
    p: &MemoryAccount,
    seed: AccountSeed,
    config: AccountTraceConfig,
) -> AccountTraceReport {
    run_with(p, &NoLabels, seed, config).await
}

fn fwd() -> AccountTraceConfig {
    AccountTraceConfig {
        min_amount: Some(1),
        ..Default::default()
    }
}

fn back() -> AccountTraceConfig {
    AccountTraceConfig {
        direction: Direction::Backward,
        min_amount: Some(1),
        ..Default::default()
    }
}

/// The victim (1) pays the scammer (2) 100 tokens in tx 1.
fn victim_pays() -> ct_core::AccountTx {
    atx(
        1,
        100,
        0,
        &eth(1),
        0,
        &[(eth(1), eth(2), tok(), 100_000_000)],
    )
}

fn seed_to(n: u16, tx: u32) -> AccountSeed {
    AccountSeed {
        tx_hash: hash(tx),
        to: eth(n),
        token: Some(eth(500)),
    }
}

fn label(n: u16, entity: &str, category: EntityCategory) -> Label {
    Label {
        address: eth(n),
        entity: entity.into(),
        category,
        claim: Claim::Attribution {
            source: "test-pack".into(),
            confidence: Confidence::High,
            as_of: None,
            url: None,
        },
        note: None,
    }
}

#[tokio::test]
async fn funds_moved_whole_are_facts_to_where_they_rest() {
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
    ]);
    let r = run(&p, seed_to(2, 1), fwd()).await;
    assert_eq!(r.seed_amount, 100_000_000);
    assert_eq!(r.leads.len(), 1);
    let l = &r.leads[0];
    assert_eq!(l.kind, LeadKind::AtRest);
    assert_eq!(l.address, Some(eth(3)));
    assert_eq!(l.amount, 100_000_000);
    assert_eq!(l.claim, Claim::Fact);
    assert_eq!(l.mixed_in, None);
    assert_eq!(l.hops, 1);
    assert_eq!(l.path, vec![hash(1), hash(2)]);
    assert_eq!(r.flows.len(), 1);
}

/// Token transfer lists do not say where a transaction sits in its block: the seed from the
/// transaction lookup (tx_index 7) is the same transfer as the history's (tx_index 0), not an
/// extra untraced inflow (it was counted twice once on real Blockscout data).
#[tokio::test]
async fn histories_without_tx_positions_still_match_the_seed() {
    let txs = [
        atx(
            1,
            100,
            7,
            &eth(1),
            0,
            &[(eth(1), eth(2), tok(), 100_000_000)],
        ),
        atx(
            2,
            101,
            3,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
    ];
    let p = MemoryAccount::new(txs.clone()).without_history_tx_index();
    let r = run(&p, seed_to(2, 1), fwd()).await;
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
    assert_eq!(r.leads[0].address, Some(eth(3)));
    assert_eq!(r.leads[0].amount, 100_000_000);
    assert_eq!(r.leads[0].claim, Claim::Fact);
    // Backward from the second transfer: the 100 came from 1, all of it.
    let p = MemoryAccount::new(txs).without_history_tx_index();
    let r = run(&p, seed_to(3, 2), back()).await;
    let from_1: u128 = r
        .flows
        .iter()
        .filter(|f| f.from == eth(1))
        .map(|f| f.seed_equivalent)
        .sum();
    assert_eq!(from_1, 100_000_000, "{:#?}", r.flows);
}

/// Tron sources do not order transactions within a block: an outflow listed before the
/// inflow that funded it (same block) must not look like a credit the history lacks.
#[tokio::test]
async fn tron_blocks_take_inflows_before_outflows() {
    // Block 101: tx 3 (sorts first by hash) pays 150 out; tx 4 brings the 50 it needed.
    let txs = [
        victim_pays(),
        atx(
            3,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 150_000_000)],
        ),
        atx(
            4,
            101,
            0,
            &eth(9),
            0,
            &[(eth(9), eth(2), tok(), 50_000_000)],
        ),
    ];
    let tron = MemoryAccount::new(txs.clone())
        .without_history_tx_index()
        .with_chain(ct_core::Chain::Tron);
    let r = run(&tron, seed_to(2, 1), fwd()).await;
    assert_eq!(r.stats.shortfalls, 0, "{:#?}", r.leads);
    let l = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(l.seed_equivalent, 100_000_000);
}

/// The same, when the inflow is not the first transfer of its transaction: the replay must
/// keep the block's order (inflows first), not re-sort by each transfer's place in its own
/// transaction (which put the outflow, index 0, before the inflow, index 1).
#[tokio::test]
async fn tron_blocks_keep_inflows_first_whatever_their_index() {
    let txs = [
        victim_pays(),
        atx(
            3,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 150_000_000)],
        ),
        atx(
            4,
            101,
            0,
            &eth(9),
            0,
            &[
                (eth(9), eth(8), tok(), 1_000_000),
                (eth(9), eth(2), tok(), 50_000_000),
            ],
        ),
    ];
    let tron = MemoryAccount::new(txs)
        .without_history_tx_index()
        .with_chain(ct_core::Chain::Tron);
    let r = run(&tron, seed_to(2, 1), fwd()).await;
    assert_eq!(r.stats.shortfalls, 0, "{:#?}", r.leads);
    let l = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(l.seed_equivalent, 100_000_000, "{:#?}", r.leads);
}

/// Address 2 receives 100 and pays 30 to 3 (tx 3) and 70 to 4 (tx 4) in block 101. Tron
/// histories give both payments the same position (`tx_index` 0, first transfer), so a
/// transfer is known by its transaction too (TRACING.md §4).
fn two_payments_in_one_block(back_to: Option<u16>) -> MemoryAccount {
    let mut txs = vec![
        victim_pays(),
        atx(
            3,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 30_000_000)],
        ),
        atx(
            4,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(4), tok(), 70_000_000)],
        ),
    ];
    if let Some(n) = back_to {
        // 7 paid 2 30 before the victim did (tx 7); 3 and 4 pass both payments on to `n`
        // in tx 5.
        txs.push(atx(
            7,
            99,
            0,
            &eth(7),
            0,
            &[(eth(7), eth(2), tok(), 30_000_000)],
        ));
        txs.push(atx(
            5,
            102,
            0,
            &eth(3),
            0,
            &[
                (eth(3), eth(n), tok(), 30_000_000),
                (eth(4), eth(n), tok(), 70_000_000),
            ],
        ));
    }
    MemoryAccount::new(txs)
        .without_history_tx_index()
        .with_chain(ct_core::Chain::Tron)
}

#[tokio::test]
async fn forward_payments_at_one_position_are_each_followed() {
    let r = run(&two_payments_in_one_block(None), seed_to(2, 1), fwd()).await;
    for (n, amount) in [(3, 30_000_000), (4, 70_000_000)] {
        let l = r.leads.iter().find(|l| l.address == Some(eth(n))).unwrap();
        assert_eq!(l.seed_equivalent, amount, "{:#?}", r.leads);
    }
    assert_eq!(r.stats.over_allocated, 0);
}

#[tokio::test]
async fn backward_payments_at_one_position_are_each_traced_back() {
    // First in, first out: the 30 to 3 is 7's 30, the 70 to 4 the victim's first 70.
    let config = AccountTraceConfig {
        rule: AllocationRule::Fifo,
        ..back()
    };
    let r = run(&two_payments_in_one_block(Some(6)), seed_to(6, 5), config).await;
    for (n, amount) in [(3, 30_000_000), (4, 70_000_000)] {
        let f = r
            .flows
            .iter()
            .find(|f| f.from == eth(2) && f.to == eth(n))
            .unwrap_or_else(|| panic!("no flow 2 -> {n}: {:#?}", r.flows));
        assert_eq!(f.seed_equivalent, amount, "{:#?}", r.flows);
    }
    for (n, amount) in [(7, 30_000_000), (1, 70_000_000)] {
        let from: u128 = r
            .flows
            .iter()
            .filter(|f| f.from == eth(n))
            .map(|f| f.seed_equivalent)
            .sum();
        assert_eq!(from, amount, "from {n}: {:#?}", r.flows);
    }
}

/// Tron: the victim (1, holding 100 of its own from 9) pays 2 the seed's 100 in block 100,
/// and 2 pays some of it back to 1 in the same block. A block's inflows come first, but the
/// returning funds went through the seed transaction before they reached 1: they cannot pay
/// for it (TRACING.md §4.5, "Route order"). They rest at 1, whatever the rule; before, they
/// went round through the seed transfer again (under LIFO until the budget was used up).
#[tokio::test]
async fn traced_funds_never_return_through_a_transaction_they_passed() {
    for back in [50, 100] {
        let p = MemoryAccount::new([
            atx(9, 90, 0, &eth(9), 0, &[(eth(9), eth(1), tok(), 100)]),
            atx(1, 100, 0, &eth(1), 0, &[(eth(1), eth(2), tok(), 100)]),
            atx(2, 100, 0, &eth(2), 0, &[(eth(2), eth(1), tok(), back)]),
        ])
        .without_history_tx_index()
        .with_chain(ct_core::Chain::Tron);
        for rule in [AllocationRule::ProRata, AllocationRule::Lifo] {
            let config = AccountTraceConfig {
                rule,
                check_addresses: false,
                ..fwd()
            };
            let r = run(&p, seed_to(2, 1), config).await;
            assert!(!r.stats.budget_exhausted, "{rule:?}: {:#?}", r.flows);
            assert_eq!(r.stats.over_allocated, 0, "{rule:?}: {:#?}", r.leads);
            assert_eq!(r.flows.len(), 1, "{rule:?}: {:#?}", r.flows);
            assert_eq!((r.flows[0].from.clone(), r.flows[0].amount), (eth(2), back));
            let at_1 = r.leads.iter().find(|l| l.address == Some(eth(1))).unwrap();
            assert_eq!(at_1.kind, LeadKind::AtRest, "{at_1:#?}");
            assert_eq!((at_1.amount, at_1.certain), (back, back), "{at_1:#?}");
            assert_eq!(at_1.claim, Claim::Fact, "{at_1:#?}");
        }
    }
}

/// Backward, the same data: the seed transfer (1 to 2) is traced back to what 1 received, 2's
/// payment back in the same block among it. That payment went through the seed transaction's
/// block after the seed transaction on this route, so 2's receipt in the seed transaction
/// cannot have paid for it: it is traced back no further than 2 (credited without a transfer
/// the history shows). Before, the route went back round through the seed transfer, under
/// LIFO until the budget was used up.
#[tokio::test]
async fn backward_traced_funds_never_return_through_a_transaction_they_passed() {
    let p = MemoryAccount::new([
        atx(9, 90, 0, &eth(9), 0, &[(eth(9), eth(1), tok(), 100)]),
        atx(1, 100, 0, &eth(1), 0, &[(eth(1), eth(2), tok(), 100)]),
        atx(2, 100, 0, &eth(2), 0, &[(eth(2), eth(1), tok(), 100)]),
    ])
    .without_history_tx_index()
    .with_chain(ct_core::Chain::Tron);
    for rule in [AllocationRule::ProRata, AllocationRule::Lifo] {
        let config = AccountTraceConfig {
            rule,
            check_addresses: false,
            ..back()
        };
        let r = run(&p, seed_to(2, 1), config).await;
        assert!(!r.stats.budget_exhausted, "{rule:?}: {:#?}", r.flows);
        assert!(
            r.flows.iter().all(|f| f.tx_hash != hash(1)),
            "{rule:?}: {:#?}",
            r.flows
        );
        let at_2: u128 = r
            .leads
            .iter()
            .filter(|l| l.address == Some(eth(2)) && l.title == "Credited without a transfer")
            .map(|l| l.seed_equivalent)
            .sum();
        let from_2: u128 = r
            .flows
            .iter()
            .filter(|f| f.from == eth(2))
            .map(|f| f.seed_equivalent)
            .sum();
        assert_eq!(at_2, from_2, "{rule:?}: {:#?}", r.leads);
        assert!(at_2 > 0, "{rule:?}: {:#?}", r.leads);
    }
}

/// Tron: 10 and 11 each pay 12 in one transaction. TronGrid's TRC-20 lists number each
/// address's own transfers in a transaction, so in 10's history and in 11's both payments
/// have index 0: they are still two transfers (their senders differ), not one traced inflow
/// of 120 matched to 10's 50 with 11's 70 taken for other funds.
#[tokio::test]
async fn tron_two_senders_numbered_alike_are_two_transfers() {
    let p = MemoryAccount::new([
        atx(1, 100, 0, &eth(1), 0, &[(eth(1), eth(2), tok(), 120)]),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(10), tok(), 50), (eth(2), eth(11), tok(), 70)],
        ),
        atx(
            3,
            102,
            0,
            &eth(10),
            0,
            &[(eth(10), eth(12), tok(), 50), (eth(11), eth(12), tok(), 70)],
        ),
    ])
    .without_history_tx_index()
    .with_history_ordinals()
    .with_chain(ct_core::Chain::Tron);
    let config = AccountTraceConfig {
        check_addresses: false,
        ..fwd()
    };
    let r = run(&p, seed_to(2, 1), config).await;
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
    let l = &r.leads[0];
    assert_eq!(l.address, Some(eth(12)), "{l:#?}");
    assert_eq!((l.amount, l.certain), (120, 120), "{l:#?}");
    assert_eq!(l.claim, Claim::Fact, "{l:#?}");
}

/// Tron: in the seed transaction 1 pays 2 100, 2 passes it to 3 and 3 pays it back to 2; both
/// payments to 2 are the seed (200). The lookup numbers the transaction's event logs (two other
/// transfers come first), 3's history numbers its own transfers: 3's payment, reached from 3's
/// history, is the seed transfer from 3 under another index, so it joins that traced inflow (at
/// most its 100, with both routes' equivalent). Before, it was a second inflow 2's history
/// does not hold, and the replay invented funds for it.
#[tokio::test]
async fn tron_a_seed_transfer_numbered_differently_by_a_history_is_one_traced_inflow() {
    let p = MemoryAccount::new([atx(
        1,
        100,
        0,
        &eth(1),
        0,
        &[
            (eth(7), eth(8), tok(), 5),
            (eth(7), eth(8), tok(), 5),
            (eth(1), eth(2), tok(), 100),
            (eth(2), eth(3), tok(), 100),
            (eth(3), eth(2), tok(), 100),
        ],
    )])
    .without_history_tx_index()
    .with_history_ordinals()
    .with_chain(ct_core::Chain::Tron);
    let config = AccountTraceConfig {
        rule: AllocationRule::Fifo,
        check_addresses: false,
        ..fwd()
    };
    let r = run(&p, seed_to(2, 1), config).await;
    assert_eq!(r.seed_amount, 200);
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
    let l = &r.leads[0];
    assert_eq!(l.address, Some(eth(2)), "{l:#?}");
    assert_eq!(
        (l.amount, l.seed_equivalent, l.certain),
        (100, 200, 100),
        "{l:#?}"
    );
    assert_eq!(l.claim, Claim::Fact, "{l:#?}");
    assert_eq!(r.flows.len(), 2, "{:#?}", r.flows);
}

/// Backward, 2 received 1 token from each of 31, 32 and 33 and paid all 3 to 3; 2 of them are
/// traced back (a continued trace's share). What each source put in is 1, and no part of a
/// transfer is more than the transfer: the 2 go 1 and 1 to the first two sources (§5.1, split),
/// not 2 to the first.
#[tokio::test]
async fn backward_parts_never_exceed_their_transfer() {
    let p = MemoryAccount::new([
        atx(31, 90, 0, &eth(31), 0, &[(eth(31), eth(2), tok(), 1)]),
        atx(32, 91, 0, &eth(32), 0, &[(eth(32), eth(2), tok(), 1)]),
        atx(33, 92, 0, &eth(33), 0, &[(eth(33), eth(2), tok(), 1)]),
        atx(1, 100, 0, &eth(2), 0, &[(eth(2), eth(3), tok(), 3)]),
    ]);
    let config = AccountTraceConfig {
        seed_share: Some(2),
        check_addresses: false,
        ..back()
    };
    let r = run(&p, seed_to(3, 1), config).await;
    let amounts: Vec<(u16, u128)> = [31, 32, 33]
        .into_iter()
        .map(|n| {
            let a = r
                .flows
                .iter()
                .filter(|f| f.from == eth(n))
                .map(|f| f.amount)
                .sum::<u128>()
                + r.small_branches
                    .iter()
                    .filter(|b| b.from == eth(n))
                    .map(|b| b.amount)
                    .sum::<u128>();
            (n, a)
        })
        .collect();
    assert_eq!(amounts, vec![(31, 1), (32, 1), (33, 0)], "{:#?}", r.flows);
}

/// `over_allocated` is what addresses sent on beyond what their traced inflows carry in the
/// end (TRACING.md §4.5 rule 7): leads + fees + small branches = the traced amount + it,
/// exactly. Pro rata on Tron with funds coming back to 3: rounding moves a unit of seed
/// equivalent between outflows from one replay to the next, and an outflow whose equivalent
/// fell and rose again was counted on every step it was low (6 here, where 3 were sent on
/// beyond what is carried; found by a fuzz of same-block data).
#[tokio::test]
async fn over_allocated_is_what_was_sent_on_beyond_what_is_carried() {
    let t = |n: u32, block: u64, i: u32, payer: u16, moves: &[(u16, u16, u128)]| {
        let moves: Vec<_> = moves
            .iter()
            .map(|(f, to, a)| (eth(*f), eth(*to), tok(), *a))
            .collect();
        atx(n, block, i, &eth(payer), 0, &moves)
    };
    let p = MemoryAccount::new([
        t(3, 13, 0, 103, &[(103, 3, 41)]),
        t(8, 100, 1, 3, &[(3, 6, 6)]),
        t(9, 100, 2, 6, &[(6, 3, 109)]),
        t(11, 101, 1, 3, &[(3, 1, 103), (6, 1, 13)]),
        t(12, 101, 2, 2, &[(6, 3, 14)]),
        t(14, 102, 1, 1, &[(1, 3, 77)]),
        t(15, 102, 2, 2, &[(6, 1, 3)]),
        t(16, 103, 0, 3, &[(3, 1, 27), (3, 4, 8), (3, 4, 75)]),
        t(18, 103, 2, 3, &[(1, 2, 6), (3, 5, 12)]),
        t(20, 104, 1, 6, &[(2, 3, 91)]),
    ])
    .without_history_tx_index()
    .with_history_ordinals()
    .with_chain(ct_core::Chain::Tron);
    let config = AccountTraceConfig {
        max_hops: 4,
        max_addresses: 10,
        check_addresses: false,
        ..fwd()
    };
    // `run` checks leads + fees + small branches = seed + over_allocated.
    let r = run(&p, seed_to(3, 9), config).await;
    assert_eq!(
        (r.seed_amount, r.accounted(), r.stats.over_allocated),
        (109, 112, 3)
    );
}

/// Backward, one transfer reached by two routes is one traced outflow (TRACING.md §4 "Same
/// transfer, two sources"), also when the transaction lookup gives it another position than a
/// history does (Ethereum token histories do not say where a transaction sits in its block).
/// Tx 1, at position 5 of block 100: 1 pays 2 100 tokens, 2 passes them to 3, and 3 pays 100
/// back to 2. Both payments to 2 are the seed. 3's came from 2's payment, which came from 1's,
/// so 1's transfer is reached at hop 0 (a seed transfer) and again at hop 2: it is traced back
/// once, by its shorter route, for both (N16, ADR-0035 A.8). It had been two outflows, the
/// second stopped at the hop limit at 1. Reached twice, the transfer still carries at most its
/// own 100 (its seed equivalent is both routes'): the flow from 9 is 100 of 100, not 200.
#[tokio::test]
async fn backward_one_transfer_reached_twice_is_traced_back_once() {
    let p = MemoryAccount::new([
        atx(9, 90, 0, &eth(9), 0, &[(eth(9), eth(1), tok(), 100)]),
        atx(
            1,
            100,
            5,
            &eth(1),
            0,
            &[
                (eth(1), eth(2), tok(), 100),
                (eth(2), eth(3), tok(), 100),
                (eth(3), eth(2), tok(), 100),
            ],
        ),
    ])
    .without_history_tx_index();
    let config = AccountTraceConfig {
        max_hops: 2,
        check_addresses: false,
        ..back()
    };
    let r = run(&p, seed_to(2, 1), config).await;
    assert_eq!(r.seed_amount, 200);
    assert!(
        r.leads.iter().all(|l| l.address != Some(eth(1))),
        "{:#?}",
        r.leads
    );
    let from_9: Vec<_> = r.flows.iter().filter(|f| f.from == eth(9)).collect();
    assert_eq!(from_9.len(), 1, "{:#?}", r.flows);
    // Both seed transfers' funds are 1's 100: the flow carries the transfer's 100 (all of it
    // certain) and the seed equivalent of both.
    let f = from_9[0];
    assert_eq!(
        (
            f.hop,
            f.amount,
            f.transfer_amount,
            f.certain,
            f.seed_equivalent
        ),
        (1, 100, 100, 100, 200),
        "{f:#?}"
    );
    let l = r.leads.iter().find(|l| l.address == Some(eth(9))).unwrap();
    assert_eq!((l.amount, l.seed_equivalent), (100, 200), "{l:#?}");
}

/// Address 2 already holds 100 untraced tokens, receives the 100 traced, then pays 50 to 4
/// and 150 to 5.
fn mixed_wallet() -> MemoryAccount {
    MemoryAccount::new([
        atx(
            9,
            90,
            0,
            &eth(9),
            0,
            &[(eth(9), eth(2), tok(), 100_000_000)],
        ),
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(4), tok(), 50_000_000)],
        ),
        atx(
            3,
            102,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(5), tok(), 150_000_000)],
        ),
    ])
}

fn at(r: &AccountTraceReport, n: u16) -> u128 {
    r.leads
        .iter()
        .filter(|l| l.address == Some(eth(n)))
        .map(|l| l.amount)
        .sum()
}

#[tokio::test]
async fn mixed_wallets_follow_the_allocation_rule() {
    let p = mixed_wallet();
    let pr = run(&p, seed_to(2, 1), fwd()).await;
    assert_eq!((at(&pr, 4), at(&pr, 5)), (25_000_000, 75_000_000));
    // Allocations, not facts: the wallet held other funds.
    for l in &pr.leads {
        assert!(l.mixed_in.is_some(), "{l:?}");
        assert_eq!(l.confidence, Confidence::Medium);
    }
    let rule = |rule| AccountTraceConfig { rule, ..fwd() };
    let fifo = run(&p, seed_to(2, 1), rule(AllocationRule::Fifo)).await;
    assert_eq!((at(&fifo, 4), at(&fifo, 5)), (0, 100_000_000));
    let lifo = run(&p, seed_to(2, 1), rule(AllocationRule::Lifo)).await;
    assert_eq!((at(&lifo, 4), at(&lifo, 5)), (50_000_000, 50_000_000));
    let libr = run(&p, seed_to(2, 1), rule(AllocationRule::Libr)).await;
    assert_eq!((at(&libr, 4), at(&libr, 5)), (0, 100_000_000));
    let poison = run(&p, seed_to(2, 1), rule(AllocationRule::Poison)).await;
    assert_eq!((at(&poison, 4), at(&poison, 5)), (50_000_000, 150_000_000));
    // An upper bound: the amounts add up to more than was traced (their seed equivalents
    // still add up to the seed).
    assert!(poison.leads.iter().map(|l| l.amount).sum::<u128>() > poison.seed_amount);
    assert_eq!(pr.allocation, "pro-rata");
}

#[tokio::test]
async fn fees_paid_from_traced_ether_are_counted() {
    // 2 receives 1 ETH, pays 0.9 ETH to 3 with a 0.01 ETH fee: 0.09 ETH stays.
    let p = MemoryAccount::new([
        atx(1, 100, 0, &eth(1), 0, &[(eth(1), eth(2), ether(), ETH)]),
        atx(
            2,
            101,
            0,
            &eth(2),
            ETH / 100,
            &[(eth(2), eth(3), ether(), ETH * 9 / 10)],
        ),
    ]);
    let seed = AccountSeed {
        tx_hash: hash(1),
        to: eth(2),
        token: None,
    };
    let r = run(&p, seed, fwd()).await;
    assert_eq!(r.stats.fees, ETH / 100);
    assert_eq!(at(&r, 3), ETH * 9 / 10);
    assert_eq!(at(&r, 2), ETH * 9 / 100);
    // Wei amounts are written as strings.
    let json = serde_json::to_string(&r).unwrap();
    assert!(
        json.contains(&format!("\"seed_amount\":\"{ETH}\"")),
        "{json}"
    );
}

#[tokio::test]
async fn labelled_exchange_is_an_endpoint() {
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
    ]);
    let labels = MemoryLabels::new([label(3, "Example Exchange", EntityCategory::Exchange)]);
    let r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    let l = &r.leads[0];
    assert_eq!(l.kind, LeadKind::Endpoint);
    assert_eq!(l.category, Some(EntityCategory::Exchange));
    assert_eq!(l.title, "Example Exchange (exchange)");
    // The exchange's history was never read.
    assert_eq!(r.stats.histories, 1);
}

#[tokio::test]
async fn deposit_address_sweeping_to_a_busy_wallet_is_a_service() {
    // 3 receives the funds (and another customer's) and sweeps everything to hot wallet 4.
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
        atx(
            3,
            102,
            0,
            &eth(3),
            0,
            &[(eth(3), eth(4), tok(), 100_000_000)],
        ),
    ])
    .with_activity(&eth(4), 50_000, 80_000);
    let r = run(&p, seed_to(2, 1), fwd()).await;
    let l = &r.leads[0];
    assert_eq!(l.kind, LeadKind::Endpoint);
    assert_eq!(l.address, Some(eth(3)));
    assert_eq!(l.title, "Likely service: deposit address");
    let Claim::Inference { heuristic, .. } = &l.claim else {
        panic!("{l:?}")
    };
    assert_eq!(heuristic, "account.deposit_address");
    // Named after the collecting wallet's label.
    let labels = MemoryLabels::new([label(4, "Example Exchange", EntityCategory::Exchange)]);
    let r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    assert_eq!(
        r.leads[0].title,
        "Likely Example Exchange (exchange): deposit address"
    );
}

#[tokio::test]
async fn gas_funding_by_the_collecting_wallet_strengthens_a_deposit() {
    // The hot wallet 4 sends deposit address 3 a little ETH for fees before the sweep.
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            5,
            100,
            1,
            &eth(4),
            0,
            &[(eth(4), eth(3), ether(), ETH / 1_000)],
        ),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
        atx(
            3,
            102,
            0,
            &eth(3),
            21_000,
            &[(eth(3), eth(4), tok(), 100_000_000)],
        ),
    ])
    .with_activity(&eth(4), 50_000, 80_000);
    let r = run(&p, seed_to(2, 1), fwd()).await;
    let l = &r.leads[0];
    assert_eq!(l.title, "Likely service: deposit address");
    assert_eq!(l.confidence, Confidence::High);
    let Claim::Inference { evidence, .. } = &l.claim else {
        panic!("{l:?}")
    };
    assert!(
        evidence.iter().any(|e| e.contains("(for fees) came from")),
        "{evidence:?}"
    );
}

#[tokio::test]
async fn contracts_and_busy_wallets_end_the_trace() {
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(7), tok(), 60_000_000)],
        ),
        atx(
            3,
            102,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(8), tok(), 40_000_000)],
        ),
    ])
    .with_contract(&eth(7), Some("VaultV2"))
    .with_activity(&eth(8), 2_000, 0);
    let r = run(&p, seed_to(2, 1), fwd()).await;
    let c = r.leads.iter().find(|l| l.address == Some(eth(7))).unwrap();
    assert_eq!(c.title, "Sent to a contract: VaultV2 (not identified)");
    let b = r.leads.iter().find(|l| l.address == Some(eth(8))).unwrap();
    assert_eq!(b.title, "Likely service (busy wallet)");
    assert_eq!(b.confidence, Confidence::Medium);
}

#[tokio::test]
async fn swaps_continue_in_the_asset_received() {
    // 2 swaps its 100 tokens for 0.5 ETH at router 7 (paid back by an internal transfer in
    // the same transaction), then sends the ETH to 6.
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[
                (eth(2), eth(7), tok(), 100_000_000),
                (eth(7), eth(2), ether(), ETH / 2),
            ],
        ),
        atx(3, 102, 0, &eth(2), 0, &[(eth(2), eth(6), ether(), ETH / 2)]),
    ])
    .with_contract(&eth(7), Some("SwapRouter"));
    let r = run(&p, seed_to(2, 1), fwd()).await;
    assert_eq!(r.stats.swaps, 1);
    let l = r.leads.iter().find(|l| l.address == Some(eth(6))).unwrap();
    assert_eq!(l.asset.symbol, "ETH");
    assert_eq!(l.amount, ETH / 2);
    // It stands for the whole seed; amounts after a swap are allocations.
    assert_eq!(l.seed_equivalent, 100_000_000);
    assert!(l.mixed_in.is_some());
    assert!(r.flows.iter().any(|f| f.role == AccountFlowRole::Swap));
    // Both sides of the swap name the contract, structurally (not only in the note).
    let swaps: Vec<_> = r.flows.iter().filter_map(|f| f.swap.as_ref()).collect();
    assert_eq!(swaps.len(), 2, "{:#?}", r.flows);
    assert!(swaps.iter().all(|s| s.contract == eth(7)));
    // The router itself is not a lead.
    assert!(r.leads.iter().all(|l| l.address != Some(eth(7))));
}

#[tokio::test]
async fn funds_reaching_an_address_twice_are_counted_once_each() {
    // 2 sends 60 to 3 directly and 40 via 4; 3 sends everything to 5 later.
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 60_000_000)],
        ),
        atx(
            3,
            102,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(4), tok(), 40_000_000)],
        ),
        atx(
            4,
            103,
            0,
            &eth(4),
            0,
            &[(eth(4), eth(3), tok(), 40_000_000)],
        ),
        atx(
            5,
            104,
            0,
            &eth(3),
            0,
            &[(eth(3), eth(5), tok(), 100_000_000)],
        ),
    ]);
    let r = run(&p, seed_to(2, 1), fwd()).await;
    assert_eq!(at(&r, 5), 100_000_000);
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
}

#[tokio::test]
async fn cycles_end_and_balance() {
    // 2 → 3 → 2 → 3 … back and forth with a little kept each time.
    let mut txs = vec![victim_pays()];
    let mut amount = 100_000_000u128;
    for k in 0..6u32 {
        let (a, b) = if k % 2 == 0 { (2, 3) } else { (3, 2) };
        amount -= 1_000_000;
        txs.push(atx(
            10 + k,
            101 + k as u64,
            0,
            &eth(a),
            0,
            &[(eth(a), eth(b), tok(), amount)],
        ));
    }
    let p = MemoryAccount::new(txs);
    let r = run(&p, seed_to(2, 1), fwd()).await;
    assert!(
        r.leads.iter().all(|l| l.kind == LeadKind::AtRest),
        "{:#?}",
        r.leads
    );
}

#[tokio::test]
async fn hop_limit_and_budget_stop_branches() {
    let mut txs = vec![victim_pays()];
    for k in 0..5u16 {
        txs.push(atx(
            10 + k as u32,
            101 + k as u64,
            0,
            &eth(2 + k),
            0,
            &[(eth(2 + k), eth(3 + k), tok(), 100_000_000)],
        ));
    }
    let p = MemoryAccount::new(txs);
    let r = run(
        &p,
        seed_to(2, 1),
        AccountTraceConfig {
            max_hops: 2,
            ..fwd()
        },
    )
    .await;
    let l = &r.leads[0];
    assert_eq!(
        l.kind,
        LeadKind::Unexplored {
            stop: StopReason::HopLimit
        }
    );
    assert_eq!(l.hops, 2);
    let r = run(
        &p,
        seed_to(2, 1),
        AccountTraceConfig {
            max_addresses: 2,
            ..fwd()
        },
    )
    .await;
    assert!(r.stats.budget_exhausted);
    assert!(matches!(
        r.leads[0].kind,
        LeadKind::Unexplored {
            stop: StopReason::Budget
        }
    ));
}

#[tokio::test]
async fn long_histories_are_busy_wallets() {
    let mut txs = vec![victim_pays()];
    for k in 0..30u32 {
        txs.push(atx(
            100 + k,
            50 + k as u64,
            0,
            &eth(20),
            0,
            &[(eth(20), eth(3), tok(), 1_000)],
        ));
    }
    txs.push(atx(
        2,
        101,
        0,
        &eth(2),
        0,
        &[(eth(2), eth(3), tok(), 100_000_000)],
    ));
    let p = MemoryAccount::new(txs).with_page(10);
    let r = run(
        &p,
        seed_to(2, 1),
        AccountTraceConfig {
            max_history: 20,
            ..fwd()
        },
    )
    .await;
    let l = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(l.title, "Likely service (busy wallet)");
}

#[tokio::test]
async fn a_perpetrators_long_history_is_not_called_a_service() {
    // The same wallet, labelled as a ransomware group's: perpetrators' wallets are followed
    // whatever their activity (TRACING.md §4), so one whose history is past the limit is "not
    // followed" with the reason, in both directions, never "likely service".
    let mut txs = vec![victim_pays()];
    for k in 0..30u32 {
        txs.push(atx(
            100 + k,
            50 + k as u64,
            0,
            &eth(20),
            0,
            &[(eth(20), eth(3), tok(), 1_000)],
        ));
    }
    txs.push(atx(
        2,
        101,
        0,
        &eth(2),
        0,
        &[(eth(2), eth(3), tok(), 100_000_000)],
    ));
    txs.push(atx(
        3,
        102,
        0,
        &eth(3),
        0,
        &[(eth(3), eth(4), tok(), 100_000_000)],
    ));
    let p = MemoryAccount::new(txs).with_page(10);
    let labels = MemoryLabels::new([label(3, "Example Gang", EntityCategory::Ransomware)]);
    let config = |c: AccountTraceConfig| AccountTraceConfig {
        max_history: 20,
        ..c
    };
    for (seed, c) in [(seed_to(2, 1), fwd()), (seed_to(4, 3), back())] {
        let r = run_with(&p, &labels, seed, config(c)).await;
        let l = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
        assert!(
            matches!(&l.kind, LeadKind::Unexplored { stop: StopReason::Error(e) } if e.contains("more than 20 movements")),
            "{l:#?}"
        );
        assert!(r.labels_seen.iter().any(|s| s.entity == "Example Gang"));
    }
}

#[tokio::test]
async fn data_errors_are_reported() {
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
    ])
    .with_failing(&eth(3));
    let r = run(&p, seed_to(2, 1), fwd()).await;
    assert!(matches!(
        &r.leads[0].kind,
        LeadKind::Unexplored {
            stop: StopReason::Error(_)
        }
    ));
}

#[tokio::test]
async fn backward_finds_the_sources_in_proportion() {
    // 1 received 100 from A (30) and 300 from B (31), then paid 200 to 2 (the seed).
    let p = MemoryAccount::new([
        atx(
            30,
            90,
            0,
            &eth(30),
            0,
            &[(eth(30), eth(1), tok(), 100_000_000)],
        ),
        atx(
            31,
            91,
            0,
            &eth(31),
            0,
            &[(eth(31), eth(1), tok(), 300_000_000)],
        ),
        atx(
            1,
            100,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(2), tok(), 200_000_000)],
        ),
    ])
    .with_activity(&eth(30), 5_000, 5_000);
    let labels = MemoryLabels::new([label(31, "Example Exchange", EntityCategory::Exchange)]);
    let r = run_with(&p, &labels, seed_to(2, 1), back()).await;
    assert_eq!(r.seed_amount, 200_000_000);
    let a = r.leads.iter().find(|l| l.address == Some(eth(30))).unwrap();
    let b = r.leads.iter().find(|l| l.address == Some(eth(31))).unwrap();
    assert_eq!((a.amount, b.amount), (50_000_000, 150_000_000));
    assert_eq!(b.title, "Example Exchange (exchange)");
    assert_eq!(a.title, "Likely service (busy wallet)");
    assert!(r.flows.iter().all(|f| f.role == AccountFlowRole::Source));
}

#[tokio::test]
async fn backward_ends_at_newly_issued_tokens() {
    let zero = ct_core::Address::parse(
        ct_core::Chain::Ethereum,
        "0x0000000000000000000000000000000000000000",
    )
    .unwrap();
    let p = MemoryAccount::new([
        atx(
            30,
            90,
            0,
            &zero,
            0,
            &[(zero.clone(), eth(1), tok(), 100_000_000)],
        ),
        atx(
            1,
            100,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(2), tok(), 100_000_000)],
        ),
    ]);
    let r = run(&p, seed_to(2, 1), back()).await;
    let l = &r.leads[0];
    assert_eq!(l.kind, LeadKind::Mined);
    assert_eq!(l.title, "Newly issued TOK");
    assert_eq!(l.amount, 100_000_000);
}

/// A label on the zero address (one GraphSense pack had one) must not hide mints, and funds
/// sent there forward are destroyed, not "at a busy wallet".
#[tokio::test]
async fn the_zero_address_is_mint_and_burn_whatever_its_label() {
    let zero = ct_core::Address::parse(
        ct_core::Chain::Ethereum,
        "0x0000000000000000000000000000000000000000",
    )
    .unwrap();
    let txs = [
        atx(
            30,
            90,
            0,
            &zero,
            0,
            &[(zero.clone(), eth(1), tok(), 100_000_000)],
        ),
        atx(
            1,
            100,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(2), tok(), 100_000_000)],
        ),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), zero.clone(), tok(), 100_000_000)],
        ),
    ];
    let mut zero_label = label(0, "maker_FAUCET", EntityCategory::Defi);
    zero_label.address = zero.clone();
    let labels = MemoryLabels::new([zero_label]);
    let p = MemoryAccount::new(txs.clone()).with_activity(&zero, 1_000_000, 1_000_000);
    let r = run_with(&p, &labels, seed_to(2, 1), back()).await;
    assert_eq!(r.leads[0].kind, LeadKind::Mined, "{:#?}", r.leads);
    assert_eq!(r.leads[0].title, "Newly issued TOK");
    let r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    let l = &r.leads[0];
    assert_eq!(l.kind, LeadKind::Burned, "{:#?}", r.leads);
    assert_eq!(l.address, Some(zero));
    assert_eq!(l.claim, Claim::Fact);
    assert_eq!(l.amount, 100_000_000);
}

/// A wallet whose only payment swaps everything at a labelled DEX pool is swapping, not a
/// deposit address of the DEX: the swap is decoded and the funds go on in the asset received.
#[tokio::test]
async fn paying_only_a_dex_is_a_swap_not_a_deposit() {
    // 2 (the seed, exempt from the deposit check) pays 3, which swaps it all at the pool.
    let pool = eth(40);
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
        atx(
            3,
            102,
            0,
            &eth(3),
            0,
            &[
                (eth(3), pool.clone(), tok(), 100_000_000),
                (pool.clone(), eth(3), ether(), 3 * ETH),
            ],
        ),
        atx(4, 103, 0, &eth(3), 0, &[(eth(3), eth(5), ether(), 3 * ETH)]),
    ])
    .with_contract(&pool, Some("UniswapV2Pair"))
    .with_activity(&pool, 50_000, 50_000);
    let labels = MemoryLabels::new([label(40, "Uniswap", EntityCategory::Dex)]);
    let r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    assert!(
        r.leads.iter().all(|l| !l.title.contains("deposit address")),
        "{:#?}",
        r.leads
    );
    assert_eq!(r.stats.swaps, 1, "{:#?}", r.leads);
    let l = r.leads.iter().find(|l| l.address == Some(eth(5))).unwrap();
    assert_eq!(l.asset, ether());
    assert_eq!(l.seed_equivalent, 100_000_000);
}

#[tokio::test]
async fn backward_goes_through_swaps() {
    // 1 swapped 2 ETH for 100 tokens at router 7, then paid the tokens to 2 (the seed);
    // the ETH came from 40.
    let p = MemoryAccount::new([
        atx(
            40,
            90,
            0,
            &eth(40),
            0,
            &[(eth(40), eth(1), ether(), 2 * ETH)],
        ),
        atx(
            41,
            95,
            0,
            &eth(1),
            0,
            &[
                (eth(1), eth(7), ether(), 2 * ETH),
                (eth(7), eth(1), tok(), 100_000_000),
            ],
        ),
        atx(
            1,
            100,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(2), tok(), 100_000_000)],
        ),
    ])
    .with_contract(&eth(7), Some("SwapRouter"));
    let r = run(&p, seed_to(2, 1), back()).await;
    assert_eq!(r.stats.swaps, 1);
    let l = r.leads.iter().find(|l| l.address == Some(eth(40))).unwrap();
    assert_eq!(l.asset.symbol, "ETH");
    assert_eq!(l.amount, 2 * ETH);
    assert_eq!(l.seed_equivalent, 100_000_000);
    let s = r.flows.iter().find_map(|f| f.swap.as_ref()).unwrap();
    assert_eq!(s.contract, eth(7));
    // The graph starts at the seed's sender, not at the swap contract.
    let g = ct_trace::account::graph::build(&r);
    let start: Vec<_> = g.nodes.iter().filter(|n| n.seed).collect();
    assert_eq!(start.len(), 1);
    assert_eq!(start[0].address, eth(1).to_string());
}

/// Re-run as of a block: movements in later blocks are left out of the history, so the funds
/// are still held where they were.
#[tokio::test]
async fn as_of_a_block_later_movements_are_ignored() {
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            105,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
    ]);
    let as_of = |h| AccountTraceConfig {
        as_of_height: Some(h),
        ..fwd()
    };
    let r = run(&p, seed_to(2, 1), as_of(104)).await;
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
    let l = &r.leads[0];
    assert_eq!(
        (l.kind.clone(), l.address.clone()),
        (LeadKind::AtRest, Some(eth(2)))
    );
    assert_eq!(l.amount, 100_000_000);
    assert_eq!(l.claim, Claim::Fact);
    assert_eq!(l.title, "Funds at rest (still held as of block 104)");

    let r = run(&p, seed_to(2, 1), as_of(105)).await;
    assert_eq!(r.leads[0].address, Some(eth(3)), "{:#?}", r.leads);

    let e = trace_account(&p, &NoLabels, seed_to(2, 1), as_of(99), &mut |_| {})
        .await
        .unwrap_err();
    assert!(e.to_string().contains("after block 99"), "{e}");
}

/// A Safe multisig is a contract that holds its owners' funds like a plain address: funds
/// are followed through it, while another contract ends the trace.
#[tokio::test]
async fn smart_contract_wallets_are_followed_through() {
    let txs = [
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_000)],
        ),
        atx(
            3,
            102,
            0,
            &eth(7),
            0,
            &[(eth(3), eth(4), tok(), 100_000_000)],
        ),
    ];
    let safe = MemoryAccount::new(txs.clone()).with_contract(&eth(3), Some("GnosisSafeProxy"));
    let r = run(&safe, seed_to(2, 1), fwd()).await;
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
    assert_eq!(r.leads[0].address, Some(eth(4)));
    assert_eq!(r.leads[0].kind, LeadKind::AtRest);
    assert_eq!(r.leads[0].claim, Claim::Fact);

    let pool = MemoryAccount::new(txs).with_contract(&eth(3), Some("UniswapV2Pair"));
    let r = run(&pool, seed_to(2, 1), fwd()).await;
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
    assert_eq!(r.leads[0].address, Some(eth(3)));
    assert_eq!(r.leads[0].kind, LeadKind::Endpoint);
}

#[tokio::test]
async fn bad_seeds_are_refused() {
    let p = MemoryAccount::new([victim_pays()]);
    let e = trace_account(&p, &NoLabels, seed_to(3, 1), fwd(), &mut |_| {}).await;
    assert!(e.is_err());
    let e = trace_account(
        &p,
        &NoLabels,
        seed_to(2, 1),
        AccountTraceConfig {
            seed_share: Some(200_000_000),
            ..fwd()
        },
        &mut |_| {},
    )
    .await;
    assert!(e.is_err());
    // A share of 0 is refused, never read as "the whole transfer".
    let e = trace_account(
        &p,
        &NoLabels,
        seed_to(2, 1),
        AccountTraceConfig {
            seed_share: Some(0),
            ..fwd()
        },
        &mut |_| {},
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("nothing to trace"), "{e}");
}

/// Small deterministic pseudo-random generator (no extra dependency).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[tokio::test]
async fn random_graphs_always_balance() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let rules = [
        AllocationRule::ProRata,
        AllocationRule::Fifo,
        AllocationRule::Lifo,
        AllocationRule::Libr,
    ];
    for round in 0..1_000u32 {
        // Eight addresses with random starting balances, then random payments that never
        // exceed the payer's balance; the seed is one of the payments.
        let mut balances = [0u128; 9];
        let mut txs = Vec::new();
        let mut n = 1u32;
        for a in 1..=8u16 {
            let v = 1_000 + rng.below(1_000_000) as u128;
            balances[a as usize] = v;
            txs.push(atx(
                n,
                10 + a as u64,
                0,
                &eth(100 + a),
                0,
                &[(eth(100 + a), eth(a), tok(), v)],
            ));
            n += 1;
        }
        let mut seed = None;
        for step in 0..30u64 {
            let from = 1 + rng.below(8) as u16;
            let mut to = 1 + rng.below(8) as u16;
            if to == from {
                to = to % 8 + 1;
            }
            if balances[from as usize] == 0 {
                continue;
            }
            let amount = 1 + rng.below(balances[from as usize] as u64) as u128;
            balances[from as usize] -= amount;
            balances[to as usize] += amount;
            txs.push(atx(
                n,
                100 + step,
                0,
                &eth(from),
                0,
                &[(eth(from), eth(to), tok(), amount)],
            ));
            if seed.is_none() && step >= 3 {
                seed = Some((n, to));
            }
            n += 1;
        }
        let Some((seed_tx, seed_to_addr)) = seed else {
            continue;
        };
        let p = MemoryAccount::new(txs);
        let rule = rules[(round as usize) % rules.len()];
        let config = AccountTraceConfig {
            rule,
            max_hops: 1 + rng.below(6) as u32,
            ..fwd()
        };
        eprintln!("round {round} rule {rule:?} hops {}", config.max_hops);
        let backward = AccountTraceConfig {
            direction: Direction::Backward,
            ..config.clone()
        };
        let r = run(&p, seed_to(seed_to_addr, seed_tx), config).await;
        for l in &r.leads {
            assert!(l.seed_equivalent <= r.seed_amount, "{rule:?}: {l:?}");
        }
        eprintln!("round {round} backward");
        let r = run(&p, seed_to(seed_to_addr, seed_tx), backward).await;
        for l in &r.leads {
            assert!(
                l.seed_equivalent <= r.seed_amount,
                "backward {rule:?}: {l:?}"
            );
        }
    }
}

/// 2 sends 60 to 3 and 40 to 4; 4 already held 40 others and pays 70 to 3.
fn two_routes_one_mixed() -> MemoryAccount {
    MemoryAccount::new([
        atx(9, 90, 0, &eth(9), 0, &[(eth(9), eth(4), tok(), 40_000_000)]),
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 60_000_000)],
        ),
        atx(
            3,
            102,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(4), tok(), 40_000_000)],
        ),
        atx(
            4,
            103,
            0,
            &eth(4),
            0,
            &[(eth(4), eth(3), tok(), 70_000_000)],
        ),
    ])
}

/// An endpoint that takes more funds after its lead was made: the later part (35 of 4's
/// 70, pro-rata) is an allocation, so the lead's amount is no longer an on-chain fact.
#[tokio::test]
async fn an_endpoint_reached_again_through_a_mixed_wallet_is_an_allocation() {
    let p = two_routes_one_mixed();
    let labels = MemoryLabels::new([label(3, "Example Exchange", EntityCategory::Exchange)]);
    let r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    let l = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(l.amount, 95_000_000);
    assert_eq!(l.mixed_in, Some(hash(4)), "{l:#?}");
    // Without the label, the same funds rest at 3: an allocation too.
    let r = run(&p, seed_to(2, 1), fwd()).await;
    let l = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(l.kind, LeadKind::AtRest);
    assert!(l.mixed_in.is_some());
    assert_eq!(l.confidence, Confidence::Medium);
}

/// Funds at rest made as a fact that a later step gives a mixing point (TRACING.md §6) say,
/// like funds at rest mixed from the start, that the amount still held is their share.
///
/// As [`two_routes_one_mixed`], but 3's history leaves out 4's payment (its source should list
/// it, §4.5 rule 5). 3's first step holds only the 60 from 2: a fact. 4 then pays 3 its 35
/// (pro-rata, mixed in tx 4; 30 of them certain), added at its own position: 3's lead holds
/// 95, 90 of them certain, so it stays an allocation to the end. (With complete histories the
/// generated graphs that reach this hold only certain funds at the end: a fact again.)
#[tokio::test]
async fn funds_at_rest_that_become_an_allocation_say_what_is_still_held() {
    let p = two_routes_one_mixed().without_history_transfer(&eth(3), &hash(4));
    let r = run(&p, seed_to(2, 1), fwd()).await;
    let text = |m: &str| {
        format!(
            "the traced funds were mixed with other funds (mixing point: transaction {m}); the amount still held is their share under the pro-rata rule"
        )
    };
    let later = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(later.kind, LeadKind::AtRest);
    assert_eq!((later.amount, later.certain), (95_000_000, 90_000_000));
    assert_eq!(later.mixed_in, Some(hash(4)), "{later:#?}");
    assert_eq!(later.confidence, Confidence::Medium);
    assert_eq!(
        later.claim,
        Claim::Inference {
            heuristic: "allocation.pro-rata".into(),
            confidence: Confidence::Medium,
            evidence: vec![text(&hash(4))],
        }
    );
    // 4's funds at rest were mixed from its first step: the same wording.
    let first = r.leads.iter().find(|l| l.address == Some(eth(4))).unwrap();
    assert_eq!(first.kind, LeadKind::AtRest);
    let Claim::Inference { evidence, .. } = &first.claim else {
        panic!("an allocation: {first:#?}");
    };
    assert_eq!(evidence, &vec![text(first.mixed_in.as_ref().unwrap())]);
}

/// Backward through a swap whose payer is at the hop limit: the funds are counted once
/// (the swap contract's targets were also reported as "hop limit" once: 200%).
#[tokio::test]
async fn backward_swaps_at_the_hop_limit_count_once() {
    let p = MemoryAccount::new([
        atx(
            40,
            90,
            0,
            &eth(40),
            0,
            &[(eth(40), eth(1), ether(), 2 * ETH)],
        ),
        atx(
            41,
            95,
            0,
            &eth(1),
            0,
            &[
                (eth(1), eth(7), ether(), 2 * ETH),
                (eth(7), eth(1), tok(), 100_000_000),
            ],
        ),
        atx(
            1,
            100,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(2), tok(), 100_000_000)],
        ),
    ])
    .with_contract(&eth(7), Some("SwapRouter"));
    for max_hops in 1..4 {
        let r = run(&p, seed_to(2, 1), AccountTraceConfig { max_hops, ..back() }).await;
        assert!(
            r.leads.iter().all(|l| l.address != Some(eth(7))),
            "{:#?}",
            r.leads
        );
    }
}

/// A deposit address first reached at the hop limit (parked), then by a shorter route:
/// everything there is one deposit lead, not also "hop limit" (170%).
#[tokio::test]
async fn funds_parked_at_the_hop_limit_join_a_later_endpoint() {
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(5), tok(), 70_000_000)],
        ),
        atx(
            3,
            101,
            1,
            &eth(2),
            0,
            &[(eth(2), eth(7), tok(), 30_000_000)],
        ),
        atx(
            4,
            102,
            0,
            &eth(5),
            0,
            &[(eth(5), eth(6), tok(), 70_000_000)],
        ),
        atx(
            5,
            103,
            0,
            &eth(6),
            0,
            &[(eth(6), eth(3), tok(), 70_000_000)],
        ),
        atx(
            6,
            104,
            0,
            &eth(7),
            0,
            &[(eth(7), eth(3), tok(), 30_000_000)],
        ),
        atx(
            7,
            105,
            0,
            &eth(3),
            0,
            &[(eth(3), eth(4), tok(), 100_000_000)],
        ),
    ])
    .with_activity(&eth(4), 50_000, 80_000);
    let r = run(
        &p,
        seed_to(2, 1),
        AccountTraceConfig {
            max_hops: 3,
            ..fwd()
        },
    )
    .await;
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
    assert_eq!(r.leads[0].title, "Likely service: deposit address");
    assert_eq!(r.leads[0].amount, 100_000_000);
}

/// Random graphs with the things that end or redirect a branch: a busy hot wallet that
/// addresses sweep to, a labelled exchange, swaps at a router (both ways), small budgets
/// and minimums. Leads + fees + small branches = the seed, forward and backward.
#[tokio::test]
async fn random_graphs_with_services_and_swaps_always_balance() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let rules = [
        AllocationRule::ProRata,
        AllocationRule::Fifo,
        AllocationRule::Lifo,
        AllocationRule::Libr,
    ];
    const HOT: u16 = 20;
    const EXCHANGE: u16 = 21;
    const ROUTER: u16 = 7;
    let labels = MemoryLabels::new([label(
        EXCHANGE,
        "Example Exchange",
        EntityCategory::Exchange,
    )]);
    for round in 0..600u32 {
        let users: Vec<u16> = vec![1, 2, 3, 4, 5, 6, 8, 9];
        let mut tokens = [0u128; 32];
        let mut ether_bal = [0u128; 32];
        let mut txs = Vec::new();
        let mut n = 1u32;
        for (i, a) in users.iter().enumerate() {
            let v = 1_000 + rng.below(1_000_000) as u128;
            tokens[*a as usize] = v;
            txs.push(atx(
                n,
                10 + i as u64,
                0,
                &eth(100 + a),
                0,
                &[(eth(100 + a), eth(*a), tok(), v)],
            ));
            n += 1;
            let e = 1_000 + rng.below(1_000_000) as u128;
            ether_bal[*a as usize] = e;
            txs.push(atx(
                n,
                10 + i as u64,
                1,
                &eth(200 + a),
                0,
                &[(eth(200 + a), eth(*a), ether(), e)],
            ));
            n += 1;
        }
        let mut seed = None;
        for step in 0..40u64 {
            let from = users[rng.below(users.len() as u64) as usize];
            let block = 100 + step;
            let fee = if rng.below(3) == 0 {
                rng.below(50) as u128
            } else {
                0
            };
            if ether_bal[from as usize] < fee {
                continue;
            }
            ether_bal[from as usize] -= fee;
            match rng.below(10) {
                // Swap tokens for ether at the router, or ether for tokens.
                0 | 1 if tokens[from as usize] > 0 && ether_bal[from as usize] > 0 => {
                    let (give, get): (ct_core::Asset, ct_core::Asset) = if rng.below(2) == 0 {
                        (tok(), ether())
                    } else {
                        (ether(), tok())
                    };
                    let bal = if give == tok() {
                        &mut tokens
                    } else {
                        &mut ether_bal
                    };
                    let x = 1 + rng.below(bal[from as usize] as u64) as u128;
                    bal[from as usize] -= x;
                    let y = 1 + rng.below(1_000_000) as u128;
                    let got_token = get == tok();
                    if get == tok() {
                        tokens[from as usize] += y
                    } else {
                        ether_bal[from as usize] += y
                    }
                    txs.push(atx(
                        n,
                        block,
                        0,
                        &eth(from),
                        fee,
                        &[
                            (eth(from), eth(ROUTER), give, x),
                            (eth(ROUTER), eth(from), get, y),
                        ],
                    ));
                    if seed.is_none() && step >= 3 && got_token {
                        seed = Some((n, from));
                    }
                }
                // Sweep everything to the hot wallet, or pay the exchange.
                2 | 3 if tokens[from as usize] > 0 => {
                    let to = if rng.below(2) == 0 { HOT } else { EXCHANGE };
                    let x = tokens[from as usize];
                    tokens[from as usize] = 0;
                    txs.push(atx(
                        n,
                        block,
                        0,
                        &eth(from),
                        fee,
                        &[(eth(from), eth(to), tok(), x)],
                    ));
                }
                _ if tokens[from as usize] > 0 => {
                    let mut to = users[rng.below(users.len() as u64) as usize];
                    if to == from {
                        to = users
                            [(users.iter().position(|u| *u == from).unwrap() + 1) % users.len()];
                    }
                    let x = 1 + rng.below(tokens[from as usize] as u64) as u128;
                    tokens[from as usize] -= x;
                    tokens[to as usize] += x;
                    txs.push(atx(
                        n,
                        block,
                        0,
                        &eth(from),
                        fee,
                        &[(eth(from), eth(to), tok(), x)],
                    ));
                    if seed.is_none() && step >= 3 {
                        seed = Some((n, to));
                    }
                }
                _ => continue,
            }
            n += 1;
        }
        let Some((seed_tx, seed_addr)) = seed else {
            continue;
        };
        let p = MemoryAccount::new(txs)
            .with_contract(&eth(ROUTER), Some("SwapRouter"))
            .with_activity(&eth(HOT), 50_000, 80_000);
        let rule = rules[(round as usize) % rules.len()];
        let config = AccountTraceConfig {
            rule,
            max_hops: 1 + rng.below(6) as u32,
            max_addresses: 1 + rng.below(20) as u32,
            min_amount: Some(1 + rng.below(3) as u128 * 1_000),
            ..fwd()
        };
        let seed = AccountSeed {
            tx_hash: hash(seed_tx),
            to: eth(seed_addr),
            token: Some(eth(500)),
        };
        let Ok(probe) = trace_account(&p, &labels, seed.clone(), config.clone(), &mut |_| {}).await
        else {
            continue; // the minimum is more than the seed
        };
        drop(probe);
        eprintln!(
            "round {round} rule {rule:?} hops {} addresses {}",
            config.max_hops, config.max_addresses
        );
        let backward = AccountTraceConfig {
            direction: Direction::Backward,
            ..config.clone()
        };
        for config in [config, backward] {
            let r = run_with(&p, &labels, seed.clone(), config).await;
            for l in &r.leads {
                assert!(l.seed_equivalent <= r.seed_amount, "{rule:?}: {l:?}");
            }
        }
    }
}

/// One transaction pays 3 and 4 from 2 (two Transfer events, logs 0 and 1). TronGrid's
/// TRC-20 list numbers each address's own transfers in it (4's is its first), the
/// transaction lookup numbers logs: the same transfer must still be recognised, or 4's
/// funds look mixed with a copy of themselves (and backward, "credited without a transfer").
fn two_payments_in_one_tx() -> MemoryAccount {
    MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[
                (eth(2), eth(3), tok(), 60_000_000),
                (eth(2), eth(4), tok(), 40_000_000),
            ],
        ),
        atx(
            3,
            102,
            0,
            &eth(4),
            0,
            &[(eth(4), eth(5), tok(), 40_000_000)],
        ),
    ])
    .without_history_tx_index()
    .with_history_ordinals()
    .with_chain(ct_core::Chain::Tron)
}

#[tokio::test]
async fn transfers_numbered_differently_by_two_sources_are_one_transfer() {
    let p = two_payments_in_one_tx();
    let r = run(&p, seed_to(2, 1), fwd()).await;
    let l = r.leads.iter().find(|l| l.address == Some(eth(5))).unwrap();
    assert_eq!(l.amount, 40_000_000, "{:#?}", r.leads);
    assert_eq!(l.claim, Claim::Fact, "{l:#?}");
    assert!(
        r.leads.iter().all(|l| l.address != Some(eth(4))),
        "{:#?}",
        r.leads
    );
    // Seeded at the second transfer of the transaction (log 1, 4's first row).
    let r = run(&p, seed_to(4, 2), fwd()).await;
    assert_eq!(r.leads.len(), 1, "{:#?}", r.leads);
    assert_eq!(r.leads[0].claim, Claim::Fact);
    // Backward from 4 → 5: all of it from 2, then from 1.
    let r = run(&p, seed_to(5, 3), back()).await;
    // (The victim's own funding is not in the test data: that part ends at 1.)
    assert!(
        r.leads
            .iter()
            .all(|l| l.address == Some(eth(1)) || l.title != "Credited without a transfer"),
        "{:#?}",
        r.leads
    );
    let from_1: u128 = r
        .flows
        .iter()
        .filter(|f| f.from == eth(1))
        .map(|f| f.seed_equivalent)
        .sum();
    assert_eq!(from_1, 40_000_000, "{:#?}", r.flows);
}

/// Traced back from tokens paid by the swap contract itself (the seed's sender is the
/// pool): through what the recipient gave for them.
#[tokio::test]
async fn backward_from_a_swap_output_goes_through_the_swap() {
    let p = MemoryAccount::new([
        atx(
            40,
            90,
            0,
            &eth(40),
            0,
            &[(eth(40), eth(1), ether(), 2 * ETH)],
        ),
        atx(
            41,
            95,
            0,
            &eth(1),
            0,
            &[
                (eth(1), eth(7), ether(), 2 * ETH),
                (eth(7), eth(1), tok(), 100_000_000),
            ],
        ),
    ])
    .with_contract(&eth(7), Some("SwapRouter"));
    let r = run(&p, seed_to(1, 41), back()).await;
    assert_eq!(r.stats.swaps, 1, "{:#?}", r.leads);
    let l = r.leads.iter().find(|l| l.address == Some(eth(40))).unwrap();
    assert_eq!(l.amount, 2 * ETH);
}

/// Address poisoning: a look-alike address sends 2 (0.000002 tokens) of dust between the
/// traced funds' arrival and the payment of everything to 3. Every rule's amount is then an
/// allocation, but at least 100 of the payment is traced funds whatever the rule: the lead
/// says so (`certain`), and funds at rest are a fact again.
#[tokio::test]
async fn dust_does_not_make_amounts_allocations() {
    let p = MemoryAccount::new([
        victim_pays(),
        atx(8, 100, 1, &eth(8), 0, &[(eth(8), eth(2), tok(), 2)]),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_002)],
        ),
    ]);
    let r = run(&p, seed_to(2, 1), fwd()).await;
    let l = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(l.amount, 100_000_000);
    assert_eq!(l.certain, 100_000_000);
    assert!(
        l.mixed_in.is_some(),
        "where the dust came in is still recorded"
    );
    assert_eq!(l.claim, Claim::Fact, "{l:#?}");
    assert_eq!(l.confidence, Confidence::Certain);
    let f = r.flows.iter().find(|f| f.to == eth(3)).unwrap();
    assert_eq!(f.certain, 100_000_000);
    // At an exchange the identification keeps its claim; the amount is certain.
    let labels = MemoryLabels::new([label(3, "Example Exchange", EntityCategory::Exchange)]);
    let r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    assert_eq!(r.leads[0].certain, r.leads[0].amount);
    assert!(matches!(r.leads[0].claim, Claim::Attribution { .. }));
    // Backward from 3: of the 100.000002 paid, at least 100 came from the victim's payment.
    let p = MemoryAccount::new([
        atx(
            50,
            90,
            0,
            &eth(50),
            0,
            &[(eth(50), eth(1), tok(), 100_000_000)],
        ),
        victim_pays(),
        atx(8, 100, 1, &eth(8), 0, &[(eth(8), eth(2), tok(), 2)]),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(3), tok(), 100_000_002)],
        ),
    ]);
    let r = run(&p, seed_to(3, 2), back()).await;
    let f = r.flows.iter().find(|f| f.from == eth(1)).unwrap();
    assert_eq!(f.certain, 100_000_000, "{:#?}", r.flows);
}

#[tokio::test]
async fn real_mixing_keeps_only_what_is_certain() {
    // 2 held 100 others before the 100 traced: 50 to 4 may be all others; of 150 to 5,
    // 50 must be traced.
    let p = mixed_wallet();
    for rule in [
        AllocationRule::ProRata,
        AllocationRule::Fifo,
        AllocationRule::Lifo,
        AllocationRule::Libr,
        AllocationRule::Poison,
    ] {
        let r = run(&p, seed_to(2, 1), AccountTraceConfig { rule, ..fwd() }).await;
        let certain = |n| -> u128 {
            r.leads
                .iter()
                .filter(|l| l.address == Some(eth(n)))
                .map(|l| l.certain)
                .sum()
        };
        assert_eq!((certain(4), certain(5)), (0, 50_000_000), "{rule:?}");
        assert!(r.leads.iter().all(|l| l.certain <= l.amount));
    }
}

/// First in, first out: 2 held 1 other token when the 100 traced arrived; its payment of 1 to
/// 8 takes that token, so FIFO holds only traced funds when 2 pays 100 to 3. Whatever the rule,
/// only 99 of those 100 must be traced (the other token may still have been held), so the 100
/// is FIFO's allocation, not an on-chain fact (TRACING.md §5; found in the short-trace set,
/// ethereum/028, where FIFO's fees took the other funds first).
#[tokio::test]
async fn a_payment_the_bound_does_not_cover_is_an_allocation() {
    let p = MemoryAccount::new([
        atx(9, 90, 0, &eth(9), 0, &[(eth(9), eth(2), tok(), 1)]),
        atx(1, 100, 0, &eth(1), 0, &[(eth(1), eth(2), tok(), 100)]),
        atx(2, 101, 0, &eth(2), 0, &[(eth(2), eth(8), tok(), 1)]),
        atx(3, 102, 0, &eth(2), 0, &[(eth(2), eth(3), tok(), 100)]),
    ]);
    let config = AccountTraceConfig {
        rule: AllocationRule::Fifo,
        check_addresses: false,
        ..fwd()
    };
    let r = run(&p, seed_to(2, 1), config).await;
    let l = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!((l.amount, l.certain), (100, 99), "{l:#?}");
    assert_ne!(l.claim, Claim::Fact, "{l:#?}");
    assert_eq!(l.mixed_in, Some(hash(3)), "{l:#?}");
}

/// Backward, first in, first out: 2 received 100 from 30, then 100 from 31, and paid 50 (the
/// seed). FIFO says all 50 came from 30, but 2 held 31's funds too, so whatever the rule none
/// of it must have: the 50 from 30 is an allocation, not a fact (TRACING.md §5).
#[tokio::test]
async fn backward_a_source_the_bound_does_not_cover_is_an_allocation() {
    let p = MemoryAccount::new([
        atx(30, 90, 0, &eth(30), 0, &[(eth(30), eth(2), tok(), 100)]),
        atx(31, 91, 0, &eth(31), 0, &[(eth(31), eth(2), tok(), 100)]),
        atx(1, 100, 0, &eth(2), 0, &[(eth(2), eth(3), tok(), 50)]),
    ]);
    let config = AccountTraceConfig {
        rule: AllocationRule::Fifo,
        max_hops: 1,
        check_addresses: false,
        ..back()
    };
    let r = run(&p, seed_to(3, 1), config).await;
    let l = r.leads.iter().find(|l| l.address == Some(eth(30))).unwrap();
    assert_eq!((l.amount, l.certain), (50, 0), "{l:#?}");
    assert_ne!(l.claim, Claim::Fact, "{l:#?}");
    assert_eq!(l.mixed_in, Some(hash(1)), "{l:#?}");
}

/// Backward, first in, first out: one transfer (30's 100 to 2) is reached first by a route
/// that is a fact and then by one that is an allocation; it keeps the allocation's mixing
/// point, as forward (TRACING.md §4.5 "Reaching a key again"). In tx 1, 2 pays 50 to 3 (only
/// 30's funds held), receives 100 from 31, pays 100 to 4 (30's last 50 and 31's 50), and 4
/// pays 100 to 3. Both payments to 3 are the seed. The budget stops at 30: its lead holds 50
/// certain of 100, so it is an allocation.
#[tokio::test]
async fn backward_a_transfer_reached_again_through_mixing_is_an_allocation() {
    let p = MemoryAccount::new([
        atx(30, 90, 0, &eth(30), 0, &[(eth(30), eth(2), tok(), 100)]),
        atx(
            1,
            100,
            0,
            &eth(2),
            0,
            &[
                (eth(2), eth(3), tok(), 50),
                (eth(31), eth(2), tok(), 100),
                (eth(2), eth(4), tok(), 100),
                (eth(4), eth(3), tok(), 100),
            ],
        ),
    ]);
    let config = AccountTraceConfig {
        rule: AllocationRule::Fifo,
        max_addresses: 2,
        check_addresses: false,
        ..back()
    };
    let r = run(&p, seed_to(3, 1), config).await;
    let l = r.leads.iter().find(|l| l.address == Some(eth(30))).unwrap();
    assert_eq!((l.amount, l.certain), (100, 50), "{l:#?}");
    assert_ne!(l.claim, Claim::Fact, "{l:#?}");
    assert_eq!(l.mixed_in, Some(hash(1)), "{l:#?}");
}

/// The lower bound does not depend on the rule: what one rule's trace calls certain on a
/// transfer, every rule's trace carries on that transfer (forward and backward, no limits).
#[tokio::test]
async fn certain_amounts_hold_under_every_rule() {
    let mut rng = Rng(0x0DDB_1A5E_5BAD_5EED);
    let rules = [
        AllocationRule::ProRata,
        AllocationRule::Fifo,
        AllocationRule::Lifo,
        AllocationRule::Libr,
        AllocationRule::Poison,
    ];
    for _round in 0..300u32 {
        let mut balances = [0u128; 9];
        let mut txs = Vec::new();
        let mut n = 1u32;
        for a in 1..=8u16 {
            // Some addresses start with only dust.
            let v = if rng.below(3) == 0 {
                1 + rng.below(5) as u128
            } else {
                1_000 + rng.below(1_000_000) as u128
            };
            balances[a as usize] = v;
            txs.push(atx(
                n,
                10 + a as u64,
                0,
                &eth(100 + a),
                0,
                &[(eth(100 + a), eth(a), tok(), v)],
            ));
            n += 1;
        }
        let mut seed = None;
        for step in 0..30u64 {
            let from = 1 + rng.below(8) as u16;
            let mut to = 1 + rng.below(8) as u16;
            if to == from {
                to = to % 8 + 1;
            }
            if balances[from as usize] == 0 {
                continue;
            }
            // Often the whole balance (sweeps), else a random part.
            let amount = if rng.below(2) == 0 {
                balances[from as usize]
            } else {
                1 + rng.below(balances[from as usize] as u64) as u128
            };
            balances[from as usize] -= amount;
            balances[to as usize] += amount;
            txs.push(atx(
                n,
                100 + step,
                0,
                &eth(from),
                0,
                &[(eth(from), eth(to), tok(), amount)],
            ));
            if seed.is_none() && step >= 3 {
                seed = Some((n, to));
            }
            n += 1;
        }
        let Some((seed_tx, seed_addr)) = seed else {
            continue;
        };
        let p = MemoryAccount::new(txs);
        for direction in [Direction::Forward, Direction::Backward] {
            let mut per_rule = Vec::new();
            for rule in rules {
                let config = AccountTraceConfig {
                    direction,
                    rule,
                    max_hops: 100,
                    max_addresses: 1_000,
                    ..fwd()
                };
                let r = run(&p, seed_to(seed_addr, seed_tx), config).await;
                let mut m: std::collections::HashMap<(String, String, String), (u128, u128)> =
                    Default::default();
                for f in &r.flows {
                    let e = m
                        .entry((f.tx_hash.clone(), f.from.to_string(), f.to.to_string()))
                        .or_default();
                    e.0 += f.amount;
                    e.1 += f.certain;
                    assert!(f.certain <= f.amount, "{rule:?} {f:?}");
                }
                per_rule.push((rule, m));
            }
            for (ra, a) in &per_rule {
                for (k, (_, certain)) in a {
                    if *certain == 0 {
                        continue;
                    }
                    for (rb, b) in &per_rule {
                        let carried = b.get(k).map_or(0, |v| v.0);
                        assert!(
                            carried >= *certain,
                            "{direction:?}: {ra:?} says {certain} of {k:?} is certain, {rb:?} carries {carried}"
                        );
                    }
                }
            }
        }
    }
}

/// The scammer (2) sends 60 of the 100 tokens into a labelled bridge contract (3) in tx 2
/// and keeps 40; the bridge records the deposit in tx 2's receipt (ADR-0025).
fn into_bridge(deposits: Vec<ct_core::BridgeDeposit>) -> MemoryAccount {
    let mut t = atx(
        2,
        101,
        0,
        &eth(2),
        0,
        &[(eth(2), eth(3), tok(), 60_000_000)],
    );
    t.bridge_deposits = Some(deposits);
    MemoryAccount::new([victim_pays(), t]).with_contract(&eth(3), Some("L1ERC20Gateway"))
}

fn bridge_deposit(depositor: u16, amount: u128) -> ct_core::BridgeDeposit {
    ct_core::BridgeDeposit {
        index: 7,
        protocol: ct_core::BridgeProtocol::Arbitrum,
        contract: eth(3),
        relay: None,
        depositor: Some(eth(depositor)),
        recipient: "0x00000000000000000000000000000000000000aa".into(),
        token: Some(eth(500)),
        remote_token: None,
        amount,
        fee: Default::default(),
        arrival: None,
        to_chain: None,
        withdrawal: None,
        swap: None,
        wormhole: None,
    }
}

#[tokio::test]
async fn a_bridge_lead_says_where_the_bridge_recorded_the_funds_going() {
    use ct_trace::account::BridgeOutcome;
    let labels = MemoryLabels::new([label(
        3,
        "Arbitrum One (canonical bridge)",
        EntityCategory::Bridge,
    )]);
    let p = into_bridge(vec![bridge_deposit(2, 60_000_000)]);
    let r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    let lead = r
        .leads
        .iter()
        .find(|l| l.address == Some(eth(3)))
        .expect("bridge lead");
    assert_eq!(lead.kind, LeadKind::Endpoint);
    assert_eq!(lead.category, Some(EntityCategory::Bridge));
    assert_eq!(lead.bridge_exits.len(), 1);
    let x = &lead.bridge_exits[0];
    assert_eq!(
        (x.tx_hash.as_str(), x.amount, x.transfer_amount),
        (hash(2).as_str(), 60_000_000, 60_000_000)
    );
    match &x.outcome {
        BridgeOutcome::Recorded {
            destination,
            deposit,
            identical,
            ..
        } => {
            assert_eq!(destination, "Arbitrum One (canonical bridge)");
            assert_eq!(
                deposit.recipient,
                "0x00000000000000000000000000000000000000aa"
            );
            assert_eq!(*identical, 0);
        }
        o => panic!("{o:?}"),
    }
    // Other leads carry none.
    assert!(
        r.leads
            .iter()
            .filter(|l| l.address != Some(eth(3)))
            .all(|l| l.bridge_exits.is_empty())
    );

    // A record by someone else is not this transfer's: said, not guessed.
    let p = into_bridge(vec![bridge_deposit(9, 60_000_000)]);
    let r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    let lead = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert!(matches!(
        lead.bridge_exits[0].outcome,
        BridgeOutcome::NotRecorded { .. }
    ));

    // Backward traces do not read deposits.
    let r = run_with(&p, &labels, seed_to(2, 1), back()).await;
    assert!(r.leads.iter().all(|l| l.bridge_exits.is_empty()));
}

/// A trace that starts with the transfer into the bridge: the start address is followed
/// whatever its label, but a contract is not followed, so its label is the endpoint and the
/// bridge's record is read.
#[tokio::test]
async fn a_trace_that_starts_at_a_bridge_reads_its_record() {
    use ct_trace::account::BridgeOutcome;
    let labels = MemoryLabels::new([label(
        3,
        "Arbitrum One (canonical bridge)",
        EntityCategory::Bridge,
    )]);
    let p = into_bridge(vec![bridge_deposit(2, 60_000_000)]);
    let r = run_with(&p, &labels, seed_to(3, 2), fwd()).await;
    let lead = r
        .leads
        .iter()
        .find(|l| l.address == Some(eth(3)))
        .expect("bridge lead");
    assert_eq!(
        (lead.kind.clone(), lead.category),
        (LeadKind::Endpoint, Some(EntityCategory::Bridge))
    );
    assert!(lead.title.contains("Arbitrum One"), "{}", lead.title);
    assert!(
        matches!(
            lead.bridge_exits[..],
            [ct_trace::account::BridgeExit {
                outcome: BridgeOutcome::Recorded { .. },
                ..
            }]
        ),
        "{:?}",
        lead.bridge_exits
    );
    // Without the label it is a contract, not followed.
    let r = run_with(&p, &MemoryLabels::new([]), seed_to(3, 2), fwd()).await;
    let lead = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert!(
        lead.title.starts_with("Sent to a contract"),
        "{}",
        lead.title
    );
    assert!(lead.bridge_exits.is_empty());
}

/// Answers every derived deposit with an arrival on Base, the rest as not known.
struct OnBase;

#[async_trait::async_trait]
impl ct_trace::account::ArrivalReader for OnBase {
    async fn arrival(&self, d: &ct_core::BridgeDeposit) -> ct_core::ArrivalOutcome {
        match &d.arrival {
            Some(r) => ct_core::ArrivalOutcome::Arrived(ct_core::BridgeArrival {
                chain: r.chain,
                tx_hash: r.tx_hash.clone(),
                block_height: 7,
                time: 1,
                recipient: ct_core::Address::parse(r.chain, &d.recipient).unwrap(),
                asset: ct_core::Asset::native(r.chain),
                amount: d.amount,
                event_index: None,
                withdrawal: None,
            }),
            None => ct_core::ArrivalOutcome::Unknown {
                reason: "not derived".into(),
            },
        }
    }
}

#[tokio::test]
async fn recorded_deposits_are_looked_up_where_they_went() {
    let labels = MemoryLabels::new([label(
        3,
        "Base (canonical bridge, OP Stack)",
        EntityCategory::Bridge,
    )]);
    let mut d = bridge_deposit(2, 60_000_000);
    d.arrival = Some(ct_core::ArrivalRef {
        chain: ct_core::Chain::Base,
        tx_hash: hash(77),
    });
    let p = into_bridge(vec![d]);
    let mut r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    let found = ct_trace::account::read_arrivals(&mut r, &OnBase).await;
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].chain, found[0].tx_hash.as_str()),
        (ct_core::Chain::Base, hash(77).as_str())
    );
    let lead = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert!(matches!(
        lead.bridge_exits[0].arrival,
        Some(ct_core::ArrivalOutcome::Arrived(_))
    ));
    // The lead stays where it was: an endpoint of this trace, its amount unchanged.
    assert_eq!(lead.kind, LeadKind::Endpoint);

    // A deposit without a derived transaction: not known, nothing found.
    let p = into_bridge(vec![bridge_deposit(2, 60_000_000)]);
    let mut r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    assert!(
        ct_trace::account::read_arrivals(&mut r, &OnBase)
            .await
            .is_empty()
    );
    let lead = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert!(matches!(
        lead.bridge_exits[0].arrival,
        Some(ct_core::ArrivalOutcome::Unknown { .. })
    ));

    // Two identical deposits (a batch), each with its own transaction there: which one is
    // this transfer's is not known, so neither is read as its arrival.
    let mut a = bridge_deposit(2, 60_000_000);
    a.arrival = Some(ct_core::ArrivalRef {
        chain: ct_core::Chain::Base,
        tx_hash: hash(77),
    });
    let mut b = a.clone();
    b.index = 8;
    b.arrival = Some(ct_core::ArrivalRef {
        chain: ct_core::Chain::Base,
        tx_hash: hash(78),
    });
    let p = into_bridge(vec![a, b]);
    let mut r = run_with(&p, &labels, seed_to(2, 1), fwd()).await;
    assert!(
        ct_trace::account::read_arrivals(&mut r, &OnBase)
            .await
            .is_empty()
    );
    let lead = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    let Some(ct_core::ArrivalOutcome::Unknown { reason }) = &lead.bridge_exits[0].arrival else {
        panic!("{:?}", lead.bridge_exits[0].arrival)
    };
    assert!(
        reason.contains("2 identical deposits") && reason.contains("on Base"),
        "{reason}"
    );
}

/// A contract (9) pays the seed's 1 ETH to 2 inside someone's transaction (an internal
/// transfer), 2 pays it on to 3 in block 110; on a source without internal transfers
/// (ADR-0026). `extra`: the block where the contract pays 2 another 0.5 ETH, unlisted too.
fn paid_by_a_contract(extra: Option<u64>) -> MemoryAccount {
    let mut txs = vec![
        atx(
            1,
            100,
            0,
            &eth(8),
            0,
            &[(eth(8), eth(9), ether(), 1), (eth(9), eth(2), ether(), ETH)],
        ),
        atx(2, 110, 0, &eth(2), 0, &[(eth(2), eth(3), ether(), ETH)]),
    ];
    if let Some(block) = extra {
        txs.push(atx(
            3,
            block,
            1,
            &eth(8),
            0,
            &[
                (eth(8), eth(9), ether(), 1),
                (eth(9), eth(2), ether(), ETH / 2),
            ],
        ));
    }
    MemoryAccount::new(txs)
        .with_contract(&eth(9), None)
        .without_internal()
}

fn seed_ether(n: u16, tx: u32) -> AccountSeed {
    AccountSeed {
        tx_hash: hash(tx),
        to: eth(n),
        token: None,
    }
}

#[tokio::test]
async fn an_unlisted_arrival_that_is_the_traced_inflow_is_followed() {
    let p = paid_by_a_contract(None);
    let r = run(&p, seed_ether(2, 1), fwd()).await;
    assert_eq!(r.leads.len(), 1, "{r:#?}");
    assert_eq!(r.leads[0].address.as_ref(), Some(&eth(3)));
    assert_eq!(r.leads[0].amount, ETH);
}

#[tokio::test]
async fn other_unlisted_ether_is_placed_by_balance_between_the_transfers() {
    // The contract's other 0.5 ETH arrives in block 105, between the traced arrival (100)
    // and the payment on (110): the balance places it there, as untraced funds.
    let p = paid_by_a_contract(Some(105));
    let fifo = AccountTraceConfig {
        rule: AllocationRule::Fifo,
        ..fwd()
    };
    let r = run(&p, seed_ether(2, 1), fifo).await;
    assert_eq!(r.stats.unlisted_placed, 1, "{r:#?}");
    let to3 = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(to3.amount, ETH, "first in, first out: {r:#?}");
    assert!(p.call_count("balance_at") > 0);
    // Pro rata: the payment on carries two thirds of the traced ether; the rest stays.
    let r = run(&p, seed_ether(2, 1), fwd()).await;
    let to3 = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(to3.amount, ETH * 2 / 3 + 1, "rounded up: {r:#?}");
    let at2 = r.leads.iter().find(|l| l.address == Some(eth(2))).unwrap();
    assert_eq!(at2.amount, ETH / 3, "{r:#?}");
    // After the payment on (block 120): it changes nothing that left.
    let p = paid_by_a_contract(Some(120));
    let r = run(&p, seed_ether(2, 1), fwd()).await;
    let to3 = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(to3.amount, ETH, "{r:#?}");
}

#[tokio::test]
async fn a_recorded_trace_replays_the_balances_it_read() {
    let p = paid_by_a_contract(Some(105));
    let rec = ct_trace::account::testing::AccountRecorder::new(&p);
    let a = trace_account(&rec, &NoLabels, seed_ether(2, 1), fwd(), &mut |_| {})
        .await
        .unwrap();
    let recording = rec.into_recording();
    assert!(!recording.balances.is_empty());
    let json = serde_json::to_string(&recording).unwrap();
    let replay =
        ct_trace::account::testing::AccountReplay::new(serde_json::from_str(&json).unwrap());
    let b = trace_account(&replay, &NoLabels, seed_ether(2, 1), fwd(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_string(&a.leads).unwrap(),
        serde_json::to_string(&b.leads).unwrap()
    );
}

#[tokio::test]
async fn unlisted_ether_the_trace_cannot_place_stops_it_with_the_reason() {
    // The other 0.5 ETH arrives in block 110, where 2 also pays 3: whether before or after
    // the payment, balances (one per block) cannot say.
    let p = paid_by_a_contract(Some(110));
    let r = run(&p, seed_ether(2, 1), fwd()).await;
    assert_eq!(r.leads.len(), 1, "{r:#?}");
    let l = &r.leads[0];
    assert_eq!(l.address.as_ref(), Some(&eth(2)));
    let LeadKind::Unexplored {
        stop: StopReason::Unlisted(why),
    } = &l.kind
    else {
        panic!("{l:#?}");
    };
    assert!(
        why.contains("0.5 ETH more reached this address in block 110 than"),
        "{why}"
    );
    assert!(why.contains("order within the block is unknown"), "{why}");
    // Backward, every inflow counts: the unlisted ether in the payment's block stops it too.
    let b = run(&p, seed_ether(3, 2), back()).await;
    assert_eq!(b.leads.len(), 1, "{b:#?}");
    let LeadKind::Unexplored {
        stop: StopReason::Unlisted(why),
    } = &b.leads[0].kind
    else {
        panic!("{b:#?}");
    };
    assert!(why.contains("order within the block is unknown"), "{why}");
}

/// Backward from 2's payment to 3: the ether 2 paid came from unlisted ether (a contract
/// paid it), placed by the balance; that part ends at 2, its payer not listed.
#[tokio::test]
async fn backward_unlisted_ether_placed_by_balance_is_a_source_not_followed() {
    let p = paid_by_a_contract(None);
    let r = run(&p, seed_ether(3, 2), back()).await;
    assert_eq!(r.leads.len(), 1, "{r:#?}");
    let l = &r.leads[0];
    assert_eq!(l.address.as_ref(), Some(&eth(2)));
    assert_eq!(l.amount, ETH);
    assert_eq!(l.certain, ETH, "nothing else was there: {l:#?}");
    assert_eq!(l.claim, Claim::Fact);
    let LeadKind::Unexplored {
        stop: StopReason::Unlisted(why),
    } = &l.kind
    else {
        panic!("{l:#?}");
    };
    assert!(
        why.contains("1 ETH more reached this address in blocks 0 to 109"),
        "{why}"
    );
    assert!(why.ends_with("so who paid it is unknown"), "{why}");
    assert_eq!(r.stats.unlisted_placed, 1);
    assert!(p.call_count("balance_at") > 0);
}

/// 2 holds 1 ETH paid by a contract (unlisted, block 100) and 1 ETH from 4 (listed, block
/// 105) when it pays 3 1 ETH (block 110): the rule says which part came from which, and
/// the listed part is followed back to 4.
#[tokio::test]
async fn backward_splits_a_payment_between_unlisted_and_listed_sources() {
    let mut txs = vec![
        atx(
            1,
            100,
            0,
            &eth(8),
            0,
            &[(eth(8), eth(9), ether(), 1), (eth(9), eth(2), ether(), ETH)],
        ),
        atx(5, 105, 0, &eth(4), 0, &[(eth(4), eth(2), ether(), ETH)]),
        atx(2, 110, 0, &eth(2), 0, &[(eth(2), eth(3), ether(), ETH)]),
    ];
    txs.push(atx(6, 90, 0, &eth(7), 0, &[(eth(7), eth(4), ether(), ETH)]));
    let p = MemoryAccount::new(txs)
        .with_contract(&eth(9), None)
        .without_internal();
    let unlisted_part = |r: &AccountTraceReport| -> u128 {
        r.leads
            .iter()
            .filter(|l| {
                l.address == Some(eth(2))
                    && matches!(
                        &l.kind,
                        LeadKind::Unexplored {
                            stop: StopReason::Unlisted(_)
                        }
                    )
            })
            .map(|l| l.amount)
            .sum()
    };
    let to = |r: &AccountTraceReport, n: u16| -> u128 {
        r.flows
            .iter()
            .filter(|f| f.from == eth(n) && f.to == eth(2))
            .map(|f| f.amount)
            .sum()
    };
    // Pro rata: half and half; the unlisted half is an allocation under the rule.
    let r = run(&p, seed_ether(3, 2), back()).await;
    assert_eq!(unlisted_part(&r), ETH / 2, "{r:#?}");
    assert_eq!(to(&r, 4), ETH / 2, "{r:#?}");
    let l = r.leads.iter().find(|l| l.address == Some(eth(2))).unwrap();
    assert!(l.mixed_in.is_some() && l.claim != Claim::Fact, "{l:#?}");
    // First in, first out: all of it from the contract's ether (block 100).
    let rule = |rule| AccountTraceConfig { rule, ..back() };
    let r = run(&p, seed_ether(3, 2), rule(AllocationRule::Fifo)).await;
    assert_eq!(unlisted_part(&r), ETH, "{r:#?}");
    assert_eq!(to(&r, 4), 0, "{r:#?}");
    // Last in, first out: all of it from 4 (block 105), followed back to 7.
    let r = run(&p, seed_ether(3, 2), rule(AllocationRule::Lifo)).await;
    assert_eq!(unlisted_part(&r), 0, "{r:#?}");
    assert_eq!(to(&r, 4), ETH, "{r:#?}");
    assert!(r.flows.iter().any(|f| f.from == eth(7)), "{r:#?}");
}

/// An address whose several payments are traced back ends in one lead, drawn along the first
/// route: chain order decides which, never a hash map's order (found by the short-trace set,
/// ADR-0035, where a replay drew another route than the live trace).
#[tokio::test]
async fn backward_routes_do_not_depend_on_map_order() {
    let p = MemoryAccount::new([
        atx(1, 100, 0, &eth(10), 0, &[(eth(10), eth(1), tok(), 100)]),
        atx(2, 101, 0, &eth(11), 0, &[(eth(11), eth(1), tok(), 100)]),
        atx(3, 102, 0, &eth(1), 0, &[(eth(1), eth(2), tok(), 60)]),
        atx(4, 103, 0, &eth(1), 0, &[(eth(1), eth(2), tok(), 60)]),
        atx(5, 104, 0, &eth(1), 0, &[(eth(1), eth(2), tok(), 60)]),
        atx(6, 105, 0, &eth(2), 0, &[(eth(2), eth(3), tok(), 170)]),
    ]);
    let seed = AccountSeed {
        tx_hash: hash(6),
        to: eth(3),
        token: Some(eth(500)),
    };
    let config = AccountTraceConfig {
        max_hops: 2,
        ..back()
    };
    let first = run(&p, seed.clone(), config.clone()).await;
    // Both sources are reached through each of the three payments; the first in chain order
    // (transaction 3) is the route drawn.
    for source in [eth(10), eth(11)] {
        let lead = first
            .leads
            .iter()
            .find(|l| l.address == Some(source.clone()));
        assert_eq!(lead.expect("a lead at the hop limit").path[1], hash(3));
    }
    let json = serde_json::to_string(&first).unwrap();
    for _ in 0..40 {
        let again = run(&p, seed.clone(), config.clone()).await;
        assert_eq!(serde_json::to_string(&again).unwrap(), json);
    }
}

/// Backward, a swap contract first reached by a plain payment (the larger traced amount, so
/// processed first) still traces back a swap that reaches it later (review item 1).
#[tokio::test]
async fn backward_swap_found_whichever_payment_reaches_the_contract_first() {
    let p = MemoryAccount::new([
        // 5 swapped 1 ETH (from 40) for 30 tokens at 7.
        atx(14, 70, 0, &eth(40), 0, &[(eth(40), eth(5), ether(), ETH)]),
        atx(
            13,
            80,
            0,
            &eth(5),
            0,
            &[
                (eth(5), eth(7), ether(), ETH),
                (eth(7), eth(5), tok(), 30_000_000),
            ],
        ),
        atx(
            12,
            85,
            0,
            &eth(5),
            0,
            &[(eth(5), eth(4), tok(), 30_000_000)],
        ),
        // 7 paid 2 70 tokens without a swap; 4 paid 2 the 30.
        atx(
            10,
            90,
            0,
            &eth(7),
            0,
            &[(eth(7), eth(2), tok(), 70_000_000)],
        ),
        atx(
            11,
            91,
            0,
            &eth(4),
            0,
            &[(eth(4), eth(2), tok(), 30_000_000)],
        ),
        atx(
            1,
            100,
            0,
            &eth(2),
            0,
            &[(eth(2), eth(9), tok(), 100_000_000)],
        ),
    ])
    .with_contract(&eth(7), Some("SwapRouter"));
    let r = run(&p, seed_to(9, 1), back()).await;
    assert_eq!(r.stats.swaps, 1, "{:#?}", r.leads);
    let l = r.leads.iter().find(|l| l.address == Some(eth(40))).unwrap();
    assert_eq!(l.amount, ETH);
    assert_eq!(l.seed_equivalent, 30_000_000);
    // The plain payment still ends at the contract.
    let c = r.leads.iter().find(|l| l.address == Some(eth(7))).unwrap();
    assert_eq!(c.seed_equivalent, 70_000_000);
}

/// Backward, a busy plain wallet is an endpoint, never a swap, even when the recipient gave
/// another asset in the same transaction (review item 2; forward needs a contract too).
#[tokio::test]
async fn backward_busy_wallet_is_not_a_swap() {
    let p = MemoryAccount::new([atx(
        1,
        100,
        0,
        &eth(9),
        0,
        &[
            (eth(9), eth(6), ether(), ETH),
            (eth(8), eth(9), tok(), 100_000_000),
        ],
    )])
    .with_activity(&eth(8), 2_000, 0);
    let r = run(&p, seed_to(9, 1), back()).await;
    assert_eq!(r.stats.swaps, 0, "{:#?}", r.leads);
    let l = r.leads.iter().find(|l| l.address == Some(eth(8))).unwrap();
    assert_eq!(l.title, "Likely service (busy wallet)");
    assert_eq!(l.seed_equivalent, 100_000_000);
}

/// The key's own token named differently by another transfer of the same transaction is the
/// same asset, never "another asset" of a swap (review item 5), forward and backward.
#[tokio::test]
async fn swap_tests_compare_tokens_by_contract() {
    let renamed = ct_core::Asset::token(ct_core::Chain::Ethereum, eth(500), "TOKEN", 18);
    // Forward: 2 pays the contract 100 tokens and gets 10 back as change.
    let p = MemoryAccount::new([
        victim_pays(),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[
                (eth(2), eth(7), tok(), 100_000_000),
                (eth(7), eth(2), renamed.clone(), 10_000_000),
            ],
        ),
    ])
    .with_contract(&eth(7), Some("Vault"));
    let r = run(&p, seed_to(2, 1), fwd()).await;
    assert_eq!(r.stats.swaps, 0, "{:#?}", r.flows);
    let c = r.leads.iter().find(|l| l.address == Some(eth(7))).unwrap();
    assert_eq!(c.seed_equivalent, 100_000_000);
    // Backward: the contract paid 1 the tokens; 1 paid it a fee in the same token.
    let p = MemoryAccount::new([
        atx(
            41,
            95,
            0,
            &eth(1),
            0,
            &[
                (eth(1), eth(7), renamed, 5_000_000),
                (eth(7), eth(1), tok(), 100_000_000),
            ],
        ),
        victim_pays(),
    ])
    .with_contract(&eth(7), Some("Vault"));
    let r = run(&p, seed_to(2, 1), back()).await;
    assert_eq!(r.stats.swaps, 0, "{:#?}", r.flows);
    let c = r.leads.iter().find(|l| l.address == Some(eth(7))).unwrap();
    assert_eq!(c.seed_equivalent, 100_000_000);
}

/// Swap sums of spam-token amounts near 2^128 do not overflow (review item 7).
#[tokio::test]
async fn swap_sums_near_u128_max_do_not_overflow() {
    let half = 1u128 << 127;
    let spam = ct_core::Asset::token(ct_core::Chain::Ethereum, eth(500), "TOK", 6);
    // Forward: 2 pays the router twice `half` in one transaction (2^128 in all, more than the
    // source lists it receiving) and gets ETH.
    let p = MemoryAccount::new([
        atx(
            1,
            100,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(2), spam.clone(), half)],
        ),
        atx(
            2,
            101,
            0,
            &eth(2),
            0,
            &[
                (eth(2), eth(7), spam.clone(), half),
                (eth(2), eth(7), spam.clone(), half),
                (eth(7), eth(2), ether(), ETH),
            ],
        ),
    ])
    .with_contract(&eth(7), Some("SwapRouter"));
    let r = run(&p, seed_to(2, 1), fwd()).await;
    assert_eq!(r.stats.swaps, 1, "{:#?}", r.flows);
    assert!(r.leads.iter().any(|l| l.asset == ether()));
    // Backward: the router paid 1 twice `half` for 1 ETH; 1 paid 2 `half`.
    let p = MemoryAccount::new([
        atx(40, 90, 0, &eth(40), 0, &[(eth(40), eth(1), ether(), ETH)]),
        atx(
            41,
            95,
            0,
            &eth(1),
            0,
            &[
                (eth(1), eth(7), ether(), ETH),
                (eth(7), eth(1), spam.clone(), half),
                (eth(7), eth(1), spam.clone(), half),
            ],
        ),
        atx(1, 100, 0, &eth(1), 0, &[(eth(1), eth(2), spam, half)]),
    ])
    .with_contract(&eth(7), Some("SwapRouter"));
    let r = trace_account(&p, &NoLabels, seed_to(2, 1), back(), &mut |_| {})
        .await
        .expect("trace runs");
    assert_eq!(r.stats.swaps, 1, "{:#?}", r.flows);
    assert!(r.leads.iter().any(|l| l.address == Some(eth(40))));
}

/// Backward, a labelled exchange contract is an endpoint, never swap-tested (as forward).
#[tokio::test]
async fn backward_labelled_exchange_contract_is_not_a_swap() {
    let p = MemoryAccount::new([
        atx(
            40,
            90,
            0,
            &eth(40),
            0,
            &[(eth(40), eth(1), ether(), 2 * ETH)],
        ),
        atx(
            41,
            95,
            0,
            &eth(1),
            0,
            &[
                (eth(1), eth(7), ether(), 2 * ETH),
                (eth(7), eth(1), tok(), 100_000_000),
            ],
        ),
        victim_pays(),
    ])
    .with_contract(&eth(7), Some("ExchangeWallet"));
    let labels = MemoryLabels::new([label(7, "Example Exchange", EntityCategory::Exchange)]);
    let r = run_with(&p, &labels, seed_to(2, 1), back()).await;
    assert_eq!(r.stats.swaps, 0, "{:#?}", r.flows);
    let l = r.leads.iter().find(|l| l.address == Some(eth(7))).unwrap();
    assert_eq!(l.seed_equivalent, 100_000_000);
    // A DEX label is still swap-tested.
    let labels = MemoryLabels::new([label(7, "Example DEX", EntityCategory::Dex)]);
    let r = run_with(&p, &labels, seed_to(2, 1), back()).await;
    assert_eq!(r.stats.swaps, 1, "{:#?}", r.flows);
}

/// Review D5 (reference_account DISAGREEMENTS.md): under Poison two traced holdings of a spam
/// token add up past 2^128 − 1 at one address; the replay's sums stop there (TRACING.md §5.1)
/// instead of overflowing.
#[tokio::test]
async fn poison_holdings_past_u128_max_do_not_overflow() {
    let spam = ct_core::Asset::token(ct_core::Chain::Ethereum, eth(500), "SPAM", 18);
    let big = u128::MAX - 100; // 2^128 − 101
    let pays = |n: u32, block: u64, from: u16, to: u16, amount: u128| {
        atx(
            n,
            block,
            0,
            &eth(from),
            0,
            &[(eth(from), eth(to), spam.clone(), amount)],
        )
    };
    let p = MemoryAccount::new([
        pays(2, 90, 11, 3, big),
        pays(3, 91, 12, 4, big),
        pays(1, 100, 1, 2, 20),
        pays(4, 101, 2, 3, 10),
        pays(5, 102, 2, 4, 10),
        pays(6, 103, 3, 5, big + 10),
        pays(7, 104, 4, 5, big + 10),
        pays(8, 105, 5, 6, 1_000),
    ]);
    let config = AccountTraceConfig {
        rule: AllocationRule::Poison,
        max_hops: 5,
        ..fwd()
    };
    let r = run(&p, seed_to(2, 1), config).await;
    // Y (5) pays Z (6) 1,000, all traced under Poison: the parts are cut to the payment (it
    // carries no seed equivalent, so it is a small branch).
    let b = r
        .small_branches
        .iter()
        .find(|b| b.to == eth(6))
        .unwrap_or_else(|| panic!("{r:#?}"));
    assert_eq!(b.amount, 1_000, "{b:#?}");
    assert!(
        r.leads.iter().any(|l| l.address == Some(eth(5))),
        "{:#?}",
        r.leads
    );
}

// ---- review of TRACING.md §4.5 rules 19-29 (labels, bridges, unlisted ether) ---------------

/// Facts read only to place unlisted ether never decide an address check: with checks off, a
/// busy wallet whose ether was placed is still no service wallet for a deposit check (the
/// result once depended on which key was worked on first).
#[tokio::test]
async fn facts_read_to_place_unlisted_ether_decide_no_check() {
    let p = MemoryAccount::new([
        atx(
            5,
            90,
            0,
            &eth(8),
            0,
            &[
                (eth(8), eth(9), ether(), 1),
                (eth(9), eth(4), ether(), 1000),
            ],
        ),
        atx(1, 100, 0, &eth(8), 0, &[(eth(8), eth(1), ether(), 100)]),
        atx(2, 101, 0, &eth(1), 0, &[(eth(1), eth(4), ether(), 60)]),
        atx(3, 102, 0, &eth(1), 0, &[(eth(1), eth(5), ether(), 40)]),
        atx(4, 103, 0, &eth(5), 0, &[(eth(5), eth(4), ether(), 40)]),
    ])
    .with_contract(&eth(9), None)
    .with_activity(&eth(4), 5000, 0)
    .without_internal();
    let off = AccountTraceConfig {
        check_addresses: false,
        ..fwd()
    };
    let r = run(&p, seed_ether(1, 1), off).await;
    assert!(
        r.leads.iter().all(|l| !l.title.contains("deposit address")),
        "{r:#?}"
    );
    assert_eq!(r.stats.addresses_checked, 0);
    assert!(
        r.flows.iter().any(|f| f.from == eth(5) && f.to == eth(4)),
        "{r:#?}"
    );
}

fn bridge_labels() -> MemoryLabels {
    MemoryLabels::new([Label {
        address: eth(20),
        entity: "Some Bridge".into(),
        category: EntityCategory::Bridge,
        claim: Claim::Attribution {
            source: "test".into(),
            confidence: Confidence::High,
            as_of: None,
            url: None,
        },
        note: None,
    }])
}

fn two_equal_payments_into_a_bridge() -> MemoryAccount {
    MemoryAccount::new([
        atx(1, 100, 0, &eth(8), 0, &[(eth(8), eth(1), tok(), 100)]),
        atx(
            2,
            101,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(20), tok(), 50), (eth(1), eth(20), tok(), 50)],
        ),
    ])
}

fn seed_tok(n: u16, tx: u32) -> AccountSeed {
    AccountSeed {
        tx_hash: hash(tx),
        to: eth(n),
        token: Some(eth(500)),
    }
}

/// Two transfers of one amount from one sender into a bridge in one transaction are two
/// exits, each with at most its own transfer.
#[tokio::test]
async fn bridge_exits_never_merge_two_transfers() {
    let p = two_equal_payments_into_a_bridge();
    let r = run_with(&p, &bridge_labels(), seed_tok(1, 1), fwd()).await;
    let lead = r
        .leads
        .iter()
        .find(|l| l.address == Some(eth(20)))
        .expect("the bridge lead");
    assert_eq!(lead.bridge_exits.len(), 2, "{lead:#?}");
    for e in &lead.bridge_exits {
        assert_eq!((e.amount, e.transfer_amount), (50, 50), "{e:#?}");
    }
}

/// A trace recorded with labels on replays with the labels it saw, not the live index.
#[tokio::test]
async fn a_recording_keeps_the_labels_the_trace_looked_up() {
    use ct_trace::account::testing::{AccountRecorder, AccountRecording, AccountReplay};
    let p = two_equal_payments_into_a_bridge();
    let labels = bridge_labels();
    let rec = AccountRecorder::new(&p);
    let a = trace_account(
        &rec,
        &rec.labels(&labels),
        seed_tok(1, 1),
        fwd(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let recording = rec.into_recording();
    let seen = recording.labels.as_ref().expect("labels recorded");
    assert!(seen.get(eth(20).as_str()).is_some_and(|l| l.is_some()));
    assert!(seen.get(eth(1).as_str()).is_some_and(|l| l.is_none()));
    let json = serde_json::to_string(&recording).unwrap();
    let replay = AccountReplay::new(serde_json::from_str(&json).unwrap());
    // The live index is not consulted: an empty one gives the same report.
    let b = trace_account(
        &replay,
        &replay.labels(&NoLabels),
        seed_tok(1, 1),
        fwd(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert!(replay.misses().is_empty(), "{:?}", replay.misses());
    assert_eq!(
        serde_json::to_string(&a.leads).unwrap(),
        serde_json::to_string(&b.leads).unwrap()
    );
    assert_eq!(
        serde_json::to_string(&a.labels_seen).unwrap(),
        serde_json::to_string(&b.labels_seen).unwrap()
    );
    // A recording from before labels were kept replays with the labels given.
    let old: AccountRecording =
        serde_json::from_str(r#"{"chain":null,"txs":{},"accounts":{},"history":{}}"#).unwrap();
    assert!(old.labels.is_none());
}

/// A replay names the recorded source in its texts, as the live trace did.
#[tokio::test]
async fn a_replay_names_the_recorded_source() {
    let p = paid_by_a_contract(Some(110));
    let rec = ct_trace::account::testing::AccountRecorder::new(&p);
    let a = trace_account(&rec, &NoLabels, seed_ether(2, 1), fwd(), &mut |_| {})
        .await
        .unwrap();
    let json = serde_json::to_string(&rec.into_recording()).unwrap();
    let replay =
        ct_trace::account::testing::AccountReplay::new(serde_json::from_str(&json).unwrap());
    let b = trace_account(&replay, &NoLabels, seed_ether(2, 1), fwd(), &mut |_| {})
        .await
        .unwrap();
    assert!(a.leads[0].title.contains("memory does not list"), "{a:#?}");
    assert_eq!(
        serde_json::to_string(&a.leads).unwrap(),
        serde_json::to_string(&b.leads).unwrap()
    );
}

/// A traced inflow that is only part of a transfer the history lacks: the whole transfer is
/// what arrived unlisted (placing compares the transfer, not the traced share), and the rest
/// of it is other funds there.
#[tokio::test]
async fn a_traced_share_of_an_unlisted_transfer_is_placed_by_the_transfer() {
    let p = paid_by_a_contract(None);
    let half = AccountTraceConfig {
        seed_share: Some(ETH / 2),
        ..fwd()
    };
    let r = run(&p, seed_ether(2, 1), half).await;
    assert!(
        r.leads
            .iter()
            .all(|l| !matches!(l.kind, LeadKind::Unexplored { .. })),
        "{r:#?}"
    );
    let to3 = r.leads.iter().find(|l| l.address == Some(eth(3))).unwrap();
    assert_eq!(to3.amount, ETH / 2, "{r:#?}");
    assert_eq!(r.stats.shortfalls, 0, "{r:#?}");
}

/// A traced inflow at the hop limit is other funds in the replay, and so in placing: its
/// unlisted ether is placed as other funds, never left out of both (which made a shortfall).
#[tokio::test]
async fn hop_limit_inflows_count_alike_in_placing_and_the_replay() {
    let p = MemoryAccount::new([
        atx(1, 100, 0, &eth(8), 0, &[(eth(8), eth(1), tok(), 100)]),
        atx(
            2,
            101,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(9), tok(), 50), (eth(9), eth(1), ether(), 500)],
        ),
        atx(3, 102, 0, &eth(1), 0, &[(eth(1), eth(2), tok(), 50)]),
        atx(4, 103, 0, &eth(2), 0, &[(eth(2), eth(1), tok(), 50)]),
        atx(
            5,
            104,
            0,
            &eth(1),
            0,
            &[(eth(1), eth(9), tok(), 50), (eth(9), eth(1), ether(), 300)],
        ),
        atx(6, 105, 0, &eth(1), 0, &[(eth(1), eth(7), ether(), 800)]),
    ])
    .with_contract(&eth(9), None)
    .without_internal();
    let cfg = AccountTraceConfig {
        max_hops: 3,
        ..fwd()
    };
    let r = run(&p, seed_tok(1, 1), cfg).await;
    assert_eq!(r.stats.swaps, 2, "{r:#?}");
    assert!(
        r.leads.iter().any(|l| l.address == Some(eth(1))
            && l.asset.contract.is_none()
            && l.title == "Not followed: hop limit reached"),
        "{r:#?}"
    );
    assert_eq!(r.stats.shortfalls, 0, "{r:#?}");
}

/// A balance that cannot be read names the piece being placed and the blocks being read.
#[tokio::test]
async fn a_placement_that_cannot_read_names_where_it_was_reading() {
    let p = paid_by_a_contract(Some(105)).with_failing_balance(&eth(2), 100);
    let r = run(&p, seed_ether(2, 1), fwd()).await;
    let why = r
        .leads
        .iter()
        .find_map(|l| match &l.kind {
            LeadKind::Unexplored {
                stop: StopReason::Unlisted(w),
            } => Some(w.clone()),
            _ => None,
        })
        .expect("stopped");
    assert!(
        why.starts_with("1.5 ETH more reached this address in blocks 0 to 109 than"),
        "{why}"
    );
    assert!(
        why.contains("its balance could not be read to place it in block 100 ("),
        "{why}"
    );
}

/// Parts of one piece of unlisted ether paid by several traced payments are one lead, drawn
/// along the route of the part with the fewest hops, one hop back like any source.
#[tokio::test]
async fn a_merged_unlisted_source_takes_the_shortest_route() {
    let p = MemoryAccount::new([
        atx(
            1,
            100,
            0,
            &eth(8),
            0,
            &[(eth(8), eth(9), ether(), 1), (eth(9), eth(2), ether(), ETH)],
        ),
        atx(4, 102, 0, &eth(2), 0, &[(eth(2), eth(4), ether(), ETH / 4)]),
        atx(2, 104, 0, &eth(2), 0, &[(eth(2), eth(3), ether(), ETH / 4)]),
        atx(3, 106, 0, &eth(4), 0, &[(eth(4), eth(3), ether(), ETH / 4)]),
        atx(6, 110, 0, &eth(3), 0, &[(eth(3), eth(5), ether(), ETH / 2)]),
    ])
    .with_contract(&eth(9), None)
    .without_internal();
    let r = run(&p, seed_ether(5, 6), back()).await;
    let l = r
        .leads
        .iter()
        .find(|l| {
            l.address == Some(eth(2))
                && matches!(
                    &l.kind,
                    LeadKind::Unexplored {
                        stop: StopReason::Unlisted(_)
                    }
                )
        })
        .unwrap_or_else(|| panic!("{r:#?}"));
    assert_eq!(l.amount, ETH / 2, "{l:#?}");
    assert_eq!(l.tx_hash.as_deref(), Some(hash(2).as_str()), "{l:#?}");
    assert_eq!(l.hops, 2, "{l:#?}");
    assert_eq!(l.path, vec![hash(6), hash(2)], "{l:#?}");
}

/// 1 pays 2 two ether (tx 1, block 100); 2 pays 3 one (tx 2, block 110). In block 105, 2
/// moved native coin through a Bancor exchange (ADR-0039): its other side is not an address.
fn through_an_exchange(inflow: bool) -> MemoryAccount {
    let txs = [
        atx(1, 100, 0, &eth(1), 0, &[(eth(1), eth(2), ether(), 2 * ETH)]),
        atx(2, 110, 0, &eth(2), 0, &[(eth(2), eth(3), ether(), ETH)]),
    ];
    MemoryAccount::new(txs)
        .without_history_tx_index()
        .with_chain(ct_core::Chain::Tron)
        .with_unaddressed(
            &eth(2),
            ct_core::UnaddressedNative {
                tx_hash: hash(9),
                block_height: 105,
                time: 1_000,
                inflow,
                amount: ETH / 2,
                via: "Bancor exchange 1".into(),
            },
        )
}

#[tokio::test]
async fn native_coin_through_an_exchange_pool_stops_the_trace_with_the_reason() {
    for inflow in [false, true] {
        let p = through_an_exchange(inflow);
        // Forward: what 2 held after the exchange is unknown to the replay.
        let r = run(&p, seed_ether(2, 1), fwd()).await;
        assert_eq!(r.leads.len(), 1, "{r:#?}");
        let l = &r.leads[0];
        assert_eq!(l.address.as_ref(), Some(&eth(2)));
        assert_eq!(l.amount, 2 * ETH, "{r:#?}");
        let LeadKind::Unexplored {
            stop: StopReason::Unlisted(why),
        } = &l.kind
        else {
            panic!("{l:#?}");
        };
        let way = if inflow {
            "reached this address from Bancor exchange 1"
        } else {
            "left this address into Bancor exchange 1"
        };
        assert!(
            why.starts_with(&format!("0.5 ETH {way} in transaction ")),
            "{why}"
        );
        assert!(why.contains("(block 105)"), "{why}");
        assert!(why.contains("its other side is not an address"), "{why}");
        // Backward: where 2's payment came from cannot be replayed either.
        let b = run(&p, seed_ether(3, 2), back()).await;
        assert_eq!(b.leads.len(), 1, "{b:#?}");
        assert!(
            matches!(
                &b.leads[0].kind,
                LeadKind::Unexplored {
                    stop: StopReason::Unlisted(w)
                } if w.contains(way)
            ),
            "{b:#?}"
        );
    }
}

#[tokio::test]
async fn an_exchange_after_the_as_of_block_changes_nothing() {
    let p = through_an_exchange(false);
    let config = AccountTraceConfig {
        as_of_height: Some(104),
        ..fwd()
    };
    let r = run(&p, seed_ether(2, 1), config).await;
    assert!(
        r.leads.iter().all(|l| !matches!(
            l.kind,
            LeadKind::Unexplored {
                stop: StopReason::Unlisted(_)
            }
        )),
        "{r:#?}"
    );
}
