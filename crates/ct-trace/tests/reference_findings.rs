//! Engine bugs found by the Bitcoin reference implementation (ADR-0035 A.8): each test is the
//! smallest graph on which the engine contradicted `docs/TRACING.md`.

use ct_core::UtxoTx;
use ct_trace::testing::{MemoryBitcoin, addr, coinbase, tx, txid, with_funding};
use ct_trace::{
    Direction, LeadKind, NoLabels, Seed, StopReason, TraceConfig, TraceReport, trace_bitcoin,
};

const BTC: u64 = 100_000_000;

async fn run(p: &MemoryBitcoin, seed: Seed, config: TraceConfig) -> TraceReport {
    let r = trace_bitcoin(p, &NoLabels, seed, config, &mut |_| {})
        .await
        .unwrap();
    assert_eq!(r.accounted(), r.seed_amount, "conservation: {r:#?}");
    r
}

fn backward() -> TraceConfig {
    TraceConfig {
        direction: Direction::Backward,
        min_amount: Some(1),
        ..Default::default()
    }
}

/// E1 (§5): backward, the amount traced into a transaction so far is split over its inputs
/// as one sum, however many of its outputs are traced: two outputs traced back pass back
/// floor((a + b) × input ÷ total), not floor(a × input ÷ total) + floor(b × input ÷ total).
#[tokio::test]
async fn backward_split_is_per_transaction_not_per_traced_output() {
    // tx 2: inputs of 100,000 and 200,001 sats (newly mined), three outputs, no fee.
    let cb1 = coinbase(&txid(10), 90, &addr(10), 100_000);
    let cb2 = coinbase(&txid(11), 90, &addr(11), 200_001);
    let t2 = tx(
        &txid(2),
        100,
        &[
            (&txid(10), 0, &addr(10), 100_000),
            (&txid(11), 0, &addr(11), 200_001),
        ],
        &[
            (&addr(20), 100_000),
            (&addr(21), 100_000),
            (&addr(22), 100_001),
        ],
    );
    // tx 3 spends two of them, no fee: traced back whole, each input passes back exactly
    // its value, so 200,000 sats enter tx 2 through two of its outputs.
    let t3 = tx(
        &txid(3),
        101,
        &[
            (&txid(2), 0, &addr(20), 100_000),
            (&txid(2), 1, &addr(21), 100_000),
        ],
        &[(&addr(30), 200_000)],
    );
    let p = MemoryBitcoin::new([cb1, cb2, t2, t3]);
    let r = run(&p, Seed::Tx { txid: txid(3) }, backward()).await;
    let mined = |a: u8| {
        r.leads
            .iter()
            .find(|l| l.kind == LeadKind::Mined && l.address == Some(addr(a)))
            .map(|l| l.amount)
    };
    // 200,000 × 100,000 ÷ 300,001 = 66,666.4 and 200,000 × 200,001 ÷ 300,001 = 133,333.5.
    assert_eq!(mined(10), Some(66_666));
    assert_eq!(mined(11), Some(133_333));
    assert_eq!(r.stats.fees, 1);
}

/// A JoinMarket-style round: the traced coin (1 BTC from tx 1 at addr 2) and three others
/// each get 0.1 BTC; the traced participant gets 0.9 BTC + 400 sats back as change (output
/// 4, addr 70).
fn coinjoin_round() -> Vec<UtxoTx> {
    const E: u64 = 10_000_000;
    let victim = tx(
        &txid(1),
        100,
        &[(&txid(900), 0, &addr(1), BTC + 10_000)],
        &[(&addr(2), BTC)],
    );
    let mut cj_in: Vec<(String, u32, ct_core::Address, u64)> = vec![(txid(1), 0, addr(2), BTC)];
    for i in 0..3u8 {
        cj_in.push((
            txid(50 + u32::from(i)),
            0,
            addr(50 + i),
            30_000_000 + u64::from(i) * 7_000_000,
        ));
    }
    let cj_in: Vec<(&str, u32, &ct_core::Address, u64)> = cj_in
        .iter()
        .map(|(t, v, a, x)| (t.as_str(), *v, a, *x))
        .collect();
    let mut outs: Vec<(ct_core::Address, u64)> = (0..4u8).map(|i| (addr(60 + i), E)).collect();
    outs.push((addr(70), BTC - E + 400));
    for i in 0..3u64 {
        outs.push((addr(71 + i as u8), 30_000_000 + i * 7_000_000 - E - 900));
    }
    let outs: Vec<(&ct_core::Address, u64)> = outs.iter().map(|(a, v)| (a, *v)).collect();
    let cj = tx(&txid(2), 101, &cj_in, &outs);
    // tx 3 spends one mixed output (0) and the traced participant's change (4), no fee.
    let t3 = tx(
        &txid(3),
        102,
        &[
            (&txid(2), 0, &addr(60), E),
            (&txid(2), 4, &addr(70), BTC - E + 400),
        ],
        &[(&addr(80), BTC + 400)],
    );
    with_funding([victim, cj, t3])
}

/// E2 (§3.3, §6): backward out of a CoinJoin, only the amounts traced back through a
/// participant's matched change are inferences; what came out of the mix keeps the basis it
/// had (here a fact), whether or not another traced output of the round was a change.
#[tokio::test]
async fn coins_out_of_a_coinjoin_keep_their_basis_beside_a_traced_change() {
    let p = MemoryBitcoin::new(coinjoin_round());
    let r = run(&p, Seed::Tx { txid: txid(3) }, backward()).await;
    let mixer = r
        .leads
        .iter()
        .find(|l| l.kind == LeadKind::Endpoint && l.txid == Some(txid(2)))
        .expect("came out of the CoinJoin");
    assert_eq!(mixer.amount, 10_000_000);
    assert_eq!(mixer.mixed_in, None, "{mixer:#?}");
    let out_of_mix = r
        .flows
        .iter()
        .find(|f| f.from_coin == Some(txid(2)))
        .expect("an edge from the CoinJoin");
    assert_eq!(out_of_mix.mixed_in, None);
    // The change's own route is an inference from the CoinJoin on.
    let change = r
        .flows
        .iter()
        .find(|f| f.to_coin == Some(format!("{}:4", txid(2))))
        .expect("the change traced back");
    assert_eq!(change.mixed_in, Some(txid(2)));
}

/// E2, extended (§2 "Exact rules", `via`): the lead for what came out of a CoinJoin is drawn
/// next to the traced output that came out of the mix (the largest such), never next to a
/// participant's input that a traced change was traced back through.
#[tokio::test]
async fn the_lead_out_of_a_coinjoin_is_drawn_at_the_mixed_output_beside_a_traced_change() {
    let p = MemoryBitcoin::new(coinjoin_round());
    let r = run(&p, Seed::Tx { txid: txid(3) }, backward()).await;
    let mixer = r
        .leads
        .iter()
        .find(|l| l.kind == LeadKind::Endpoint && l.txid == Some(txid(2)))
        .expect("came out of the CoinJoin");
    // Output 0 (addr 60) came out of the mix; output 4 (addr 70) is the change, traced back
    // through the participant's input at addr 2.
    assert_eq!(mixer.via, Some(addr(60)), "{mixer:#?}");
}

/// 50 coins at distinct addresses swept into one output (tx 5); `first` is the input of
/// the start's coin, if any.
fn sweep_of_50(first: Option<(&str, u32, &ct_core::Address, u64)>) -> Vec<UtxoTx> {
    let others: Vec<(String, ct_core::Address)> = (0..50u8)
        .map(|i| (txid(100 + u32::from(i)), addr(100 + i)))
        .collect();
    let mut ins: Vec<(&str, u32, &ct_core::Address, u64)> = first.into_iter().collect();
    for (t, a) in &others {
        if ins.len() == 50 {
            break;
        }
        ins.push((t.as_str(), 0, a, 2 * BTC));
    }
    let total: u64 = ins.iter().map(|i| i.3).sum();
    vec![tx(&txid(5), 200, &ins, &[(&addr(99), total - 10_000)])]
}

/// E3 (§2): a consolidation at the start of a backward trace is followed back through its
/// inputs. Whether its inputs are old or came out of CoinJoins cannot change that, so a
/// sample that cannot be read (here: past the samples' allowance of `max_txs`) must not stop
/// the trace at its start.
#[tokio::test]
async fn a_consolidation_at_the_backward_start_is_followed_when_a_sample_fails() {
    let p = MemoryBitcoin::new(with_funding(sweep_of_50(None)));
    let r = run(
        &p,
        Seed::Tx { txid: txid(5) },
        TraceConfig {
            max_txs: 3,
            ..backward()
        },
    )
    .await;
    assert!(
        r.leads.iter().all(|l| l.hops >= 1),
        "the start was not followed: {:#?}",
        r.leads
    );
    assert_eq!(r.stats.txs_examined, 3);
}

/// E3 reported (§2 "Data errors are never silent"): a sample that cannot be read at the start
/// does not stop the start, but the report says so: the start transaction is counted, and
/// its edges' note names what could not be checked.
#[tokio::test]
async fn a_failed_sample_at_the_backward_start_is_counted_and_noted() {
    let p = MemoryBitcoin::new(with_funding(sweep_of_50(None)));
    let r = run(
        &p,
        Seed::Tx { txid: txid(5) },
        TraceConfig {
            max_txs: 3,
            ..backward()
        },
    )
    .await;
    assert_eq!(r.stats.start_input_checks_failed, 1, "{:#?}", r.stats);
    let edge = r
        .flows
        .iter()
        .find(|f| f.txid == txid(5))
        .expect("an edge of the start");
    let note = edge.note.as_deref().unwrap_or("");
    assert!(
        note.contains("could not all be checked") && note.contains("allowance"),
        "{note}"
    );
}

/// E3, forward (§2): the start address swept with 49 others is not a service stop either,
/// so a sample that cannot be read cannot stop it.
#[tokio::test]
async fn the_start_address_swept_with_others_is_followed_when_a_sample_fails() {
    let victim = tx(
        &txid(1),
        100,
        &[(&txid(900), 0, &addr(1), BTC + 10_000)],
        &[(&addr(2), BTC)],
    );
    let mut txs = vec![victim];
    txs.extend(sweep_of_50(Some((&txid(1), 0, &addr(2), BTC))));
    let p = MemoryBitcoin::new(with_funding(txs));
    let r = run(
        &p,
        Seed::Output {
            txid: txid(1),
            vout: 0,
        },
        TraceConfig {
            max_txs: 3,
            min_amount: Some(1),
            ..Default::default()
        },
    )
    .await;
    assert!(
        !r.leads.iter().any(|l| matches!(
            l.kind,
            LeadKind::Unexplored {
                stop: StopReason::Budget
            }
        )),
        "{:#?}",
        r.leads
    );
    let rest = r
        .leads
        .iter()
        .find(|l| l.address == Some(addr(99)))
        .expect("followed through the sweep");
    assert_eq!(rest.kind, LeadKind::AtRest);
}

/// E3 reported, forward: the start address's sweep is followed when a sample cannot be read,
/// and the report counts it and says on the sweep's edges what could not be checked.
#[tokio::test]
async fn a_failed_sample_at_the_forward_start_is_counted_and_noted() {
    let victim = tx(
        &txid(1),
        100,
        &[(&txid(900), 0, &addr(1), BTC + 10_000)],
        &[(&addr(2), BTC)],
    );
    let mut txs = vec![victim];
    txs.extend(sweep_of_50(Some((&txid(1), 0, &addr(2), BTC))));
    let p = MemoryBitcoin::new(with_funding(txs));
    let r = run(
        &p,
        Seed::Output {
            txid: txid(1),
            vout: 0,
        },
        TraceConfig {
            max_txs: 3,
            min_amount: Some(1),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(r.stats.start_input_checks_failed, 1, "{:#?}", r.stats);
    let edge = r
        .flows
        .iter()
        .find(|f| f.txid == txid(5))
        .expect("the sweep's edge");
    let note = edge.note.as_deref().unwrap_or("");
    assert!(
        note.contains("could not all be checked") && note.contains("allowance"),
        "{note}"
    );
}

/// E4 (§3.3 "Change in a CoinJoin"): an output is a participant's change only if no other
/// input also matches it. Here output 4 is within the fee tolerance of both the traced
/// input (the only output that is) and another input (which also matches output 5): it is
/// not identified, and the whole traced coin is the mixer lead.
#[tokio::test]
async fn a_coinjoin_output_another_input_also_matches_is_not_its_change() {
    const E: u64 = 10_000_000;
    let victim = tx(
        &txid(1),
        100,
        &[(&txid(900), 0, &addr(1), 50_010_000)],
        &[(&addr(2), 50_000_000)],
    );
    let ins: Vec<(String, ct_core::Address, u64)> = vec![
        (txid(1), addr(2), 50_000_000),
        (txid(51), addr(51), 50_050_000),
        (txid(52), addr(52), 30_000_000),
        (txid(53), addr(53), 70_000_000),
    ];
    let ins: Vec<(&str, u32, &ct_core::Address, u64)> =
        ins.iter().map(|(t, a, v)| (t.as_str(), 0, a, *v)).collect();
    let outs: Vec<(ct_core::Address, u64)> = vec![
        (addr(60), E),
        (addr(61), E),
        (addr(62), E),
        (addr(63), E),
        // The traced input wants 40,000,000; the input of 50,050,000 wants 40,050,000.
        (addr(70), 40_000_000),
        (addr(71), 40_120_000),
        (addr(72), 19_990_000),
        (addr(73), 49_990_000),
    ];
    let outs: Vec<(&ct_core::Address, u64)> = outs.iter().map(|(a, v)| (a, *v)).collect();
    let cj = tx(&txid(2), 101, &ins, &outs);
    let p = MemoryBitcoin::new(with_funding([victim, cj]));
    let r = run(
        &p,
        Seed::Output {
            txid: txid(1),
            vout: 0,
        },
        TraceConfig {
            min_amount: Some(1),
            ..Default::default()
        },
    )
    .await;
    assert!(
        r.leads.iter().all(|l| l.address != Some(addr(70))),
        "{:#?}",
        r.leads
    );
    let mixer = r
        .leads
        .iter()
        .find(|l| l.txid == Some(txid(2)))
        .expect("the mixer lead");
    assert_eq!(mixer.amount, 50_000_000);
}

/// The evidence texts of a lead's claim (none for a fact or a label).
fn evidence(l: &ct_trace::Lead) -> Vec<String> {
    match &l.claim {
        ct_core::Claim::Inference { evidence, .. } => evidence.clone(),
        _ => Vec::new(),
    }
}

/// D3 (§2 "Two passes at the end"): funds at rest in a coin not confirmed, reached through
/// an earlier transaction not confirmed, name that earlier one (the first not confirmed on
/// the path) in the evidence, like every other lead behind it; when the coin's own
/// transaction is the first, it is named once.
#[tokio::test]
async fn funds_at_rest_unconfirmed_name_the_first_unconfirmed_transaction_on_the_path() {
    let s = tx(
        &txid(1),
        199,
        &[(&txid(900), 0, &addr(1), 5_010_000)],
        &[(&addr(2), 5_000_000)],
    );
    let u1 = |confirmed: bool| {
        let mut u1 = tx(
            &txid(2),
            200,
            &[(&txid(1), 0, &addr(2), 5_000_000)],
            &[(&addr(3), 4_990_000)],
        );
        if !confirmed {
            u1.block = None;
        }
        u1
    };
    let mut u2 = tx(
        &txid(3),
        201,
        &[(&txid(2), 0, &addr(3), 4_990_000)],
        &[(&addr(4), 4_980_000)],
    );
    u2.block = None;
    let config = TraceConfig {
        max_hops: 4,
        max_txs: 50,
        min_amount: Some(1),
        check_addresses: false,
        ..Default::default()
    };
    let seed = Seed::Output {
        txid: txid(1),
        vout: 0,
    };
    for u1_confirmed in [false, true] {
        let p = MemoryBitcoin::new([s.clone(), u1(u1_confirmed), u2.clone()]);
        let r = run(&p, seed.clone(), config.clone()).await;
        let l = r
            .leads
            .iter()
            .find(|l| l.kind == LeadKind::AtRest)
            .expect("funds at rest");
        assert_eq!(l.title, "Funds at rest (unconfirmed)");
        assert_eq!(l.path, vec![txid(1), txid(2), txid(3)]);
        let ev = evidence(l);
        let naming = |t: &str| ev.iter().filter(|e| e.contains(t)).count();
        if u1_confirmed {
            assert_eq!((naming(&txid(2)), naming(&txid(3))), (0, 1), "{ev:#?}");
        } else {
            assert_eq!(naming(&txid(2)), 1, "the first unconfirmed, U1: {ev:#?}");
            assert_eq!(naming(&txid(3)), 1, "the coin's own: {ev:#?}");
        }
    }
}
