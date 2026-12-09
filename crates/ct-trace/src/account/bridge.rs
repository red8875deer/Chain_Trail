//! Which deposit a bridge recorded for a transfer into it (ADR-0025, TRACING.md §2).
//!
//! The deposit transaction's receipt holds the bridge contracts' deposit records
//! (`AccountTx::bridge_deposits`): on Ethereum, deposits into the rollups and Polygon; on a
//! rollup, withdrawals to Ethereum (ADR-0027), matched the same way. A record is this transfer's only when it was made by a
//! contract of the same bridge as the address the funds reached (both labelled, same entity),
//! in the same asset and amount, for the same depositor; records that name no depositor
//! (Hop, ADR-0031) are paired with transfers by amount, only when the transaction's transfers
//! of that amount into the bridge are as many as the bridge's records of it. Anything less
//! certain is said, not guessed: several matching records that differ are ambiguous, none is
//! "not recorded".

use ct_core::{AccountTx, Address, Asset, BridgeDeposit, Chain, EntityCategory, Label};

use super::report::BridgeOutcome;
use crate::labels::LabelLookup;

/// The bridge label of `a`, if it has one.
fn bridge_label(labels: &dyn LabelLookup, a: &Address) -> Option<Label> {
    labels
        .lookup(a)
        .filter(|l| l.category == EntityCategory::Bridge && !l.entity.is_empty())
}

/// Whether the record names `from` as its depositor: as it is, or (a deposit from Ethereum)
/// as Arbitrum and OP Stack chains alias an Ethereum contract. A record that names none could
/// be anyone's: the rule for such records decides (in [`match_deposit`]).
fn by(d: &BridgeDeposit, from: &Address) -> bool {
    let Some(depositor) = &d.depositor else {
        return true;
    };
    depositor == from
        || (d.withdrawal.is_none()
            && ct_core::l1_to_l2_alias(from).as_deref() == Some(depositor.as_str()))
}

/// Whether two records say the same about a deposit: all but their position in the
/// receipt and what each is known by on the other chain (the transaction it derives there, a
/// withdrawal's id), which identical deposits do not share. Which of them a transfer paid is
/// then not known: the record kept is one of them, and no arrival is read for it
/// (`read_arrivals`).
fn alike(a: &BridgeDeposit, b: &BridgeDeposit) -> bool {
    let key = |d: &BridgeDeposit| BridgeDeposit {
        index: 0,
        withdrawal: None,
        arrival: None,
        ..d.clone()
    };
    key(a) == key(b)
}

/// The deposit the bridge recorded for `transfer_amount` of `asset` sent by `from` to
/// `bridge` in `tx`.
pub fn match_deposit(
    tx: &AccountTx,
    from: &Address,
    bridge: &Address,
    asset: &Asset,
    transfer_amount: u128,
    labels: &dyn LabelLookup,
) -> BridgeOutcome {
    let not = |reason: String| BridgeOutcome::NotRecorded { reason };
    if tx.chain != Chain::Ethereum && !Chain::ROLLUPS.contains(&tx.chain) {
        return not(format!(
            "bridge records are not read on {}",
            tx.chain.display_name()
        ));
    }
    let Some(target) = bridge_label(labels, bridge) else {
        return not(format!("{bridge} is not a labelled bridge"));
    };
    let Some(deposits) = &tx.bridge_deposits else {
        return not(
            "the transaction was read without its deposit records (read again to see them)".into(),
        );
    };
    let same = |a: &Address| bridge_label(labels, a).is_some_and(|l| l.entity == target.entity);
    let of_bridge: Vec<&BridgeDeposit> = deposits
        .iter()
        .filter(|d| same(&d.contract) && d.relay.as_ref().is_none_or(same))
        .collect();
    // The transfer paid for the record: its amount, plus the fee the record states; or at
    // least its amount where the bridge's fee is not stated (ADR-0028).
    let matching: Vec<&BridgeDeposit> = of_bridge
        .iter()
        .copied()
        .filter(|d| {
            d.token == asset.contract && d.fee.covers(d.amount, transfer_amount) && by(d, from)
        })
        .collect();
    // A record that does not name the depositor (ADR-0031) is paired with a transfer by its
    // amount. The bridge takes each such record's amount (with its stated fee) from its caller
    // in one transfer, in the call that records it, and the funds enter the bridge there from
    // outside it. So when the transaction's transfers of that amount of the asset into the
    // bridge from outside it are as many as the bridge's records of that amount, each record
    // has its own transfer among them, and this transfer, one of them, paid for one of the
    // records: which one, only if they say the same (below).
    let mut matching = matching;
    if matching.iter().any(|d| d.depositor.is_none()) {
        let records: Vec<&BridgeDeposit> = of_bridge
            .iter()
            .copied()
            .filter(|d| d.token == asset.contract && d.fee.covers(d.amount, transfer_amount))
            .collect();
        if records
            .iter()
            .any(|d| d.depositor.is_none() && d.fee.unstated)
        {
            return not(format!(
                "a record of {} names neither the depositor nor the fee: which transfer paid \
                 it is not shown",
                target.entity
            ));
        }
        if records.iter().any(|d| d.depositor.is_some()) {
            return not(format!(
                "{} recorded deposits of this amount of the asset in the transaction that name \
                 the depositor and others that do not: which is this transfer's is not shown",
                target.entity
            ));
        }
        if asset.contract.is_none() && tx.internal_unlisted {
            return not(format!(
                "{}'s record does not name the depositor, and the source lists no ether moved \
                 by contracts on {}: how many transfers of the amount went into it is not known",
                target.entity,
                tx.chain.display_name()
            ));
        }
        let into: Vec<&ct_core::Transfer> = tx
            .transfers
            .iter()
            .filter(|t| {
                t.asset.contract == asset.contract
                    && t.amount.raw == transfer_amount
                    && same(&t.to)
                    && !same(&t.from)
            })
            .collect();
        if !into.iter().any(|t| t.from == *from && t.to == *bridge) {
            return not(format!(
                "{}'s record does not name the depositor, and this transfer is not among the \
                 transaction's transfers of the asset into it from outside it",
                target.entity
            ));
        }
        if into.len() != records.len() {
            return not(format!(
                "{} recorded {} deposit(s) of this amount of the asset in the transaction, not \
                 naming the depositor, and the transaction made {} transfer(s) of that amount \
                 into it from outside it: a record that does not name the depositor is paired \
                 with a transfer only when there are as many of each",
                target.entity,
                records.len(),
                into.len()
            ));
        }
        matching = records;
    }
    // A record that does not state the fee is matched by the depositor alone: only when this
    // is the depositor's one transfer of the asset into the bridge in the transaction, and
    // the one record it could be.
    if matching.iter().any(|d| d.fee.unstated) {
        let into = tx
            .transfers
            .iter()
            .filter(|t| t.asset.contract == asset.contract && t.from == *from && same(&t.to))
            .count();
        if into > 1 || matching.len() > 1 {
            return not(format!(
                "{} recorded {} deposit(s) by this sender without stating its fee, and the \
                 sender made {into} transfer(s) of the asset into it in the transaction: \
                 which record is this transfer's is not shown",
                target.entity,
                matching.len()
            ));
        }
    }
    let Some(first) = matching.first() else {
        return not(match (deposits.len(), of_bridge.len()) {
            (0, _) => "the transaction has no deposit record this app reads (a bridge or \
                       method it does not decode, or not a deposit)"
                .into(),
            (n, 0) => format!(
                "the transaction's {n} deposit record(s) are not by contracts of {}",
                target.entity
            ),
            (_, n) => format!(
                "none of {}'s {n} deposit record(s) in the transaction is for this transfer \
                 (asset, amount and depositor)",
                target.entity
            ),
        });
    };
    // Records that match the transfer equally are its record only when they say the same
    // (recipient, chain, token, amount, fee). Which of them it is stays unknown: they differ
    // only in their position and what the other chain knows each by, so no arrival is read
    // for them (`read_arrivals`).
    if matching.iter().any(|d| !alike(d, first)) {
        let mut recipients: Vec<String> = matching.iter().map(|d| d.recipient.clone()).collect();
        recipients.sort();
        recipients.dedup();
        return BridgeOutcome::Ambiguous { recipients };
    }
    // The label of the contract that recorded it says where the bridge leads.
    let recorder = bridge_label(labels, &first.contract).expect("checked above");
    BridgeOutcome::Recorded {
        destination: recorder.entity,
        destination_claim: recorder.claim,
        deposit: Box::new((*first).clone()),
        identical: (matching.len() - 1) as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::labels::MemoryLabels;
    use ct_core::{BridgeProtocol, Claim, Confidence};

    fn eth(a: &str) -> Address {
        Address::parse(Chain::Ethereum, a).unwrap()
    }

    const USER: &str = "0x6df5c685568bd5ddb77644803b147d3122a5ad5e";
    const GATEWAY: &str = "0xa3a7b6f88361f48403514059f1f16c8e78d60eec";
    const NOVA_GATEWAY: &str = "0xb2535b988dce19f9d71dfb22db6da744acac21bf";
    const INBOX: &str = "0x4dbd4fc535ac27206064b68ffcf827b0a60bab3f";
    const ARB_BRIDGE: &str = "0x8315177ab297ba92a06054ce80a67ed4dbd7ed3a";
    const PENDLE: &str = "0x808507121b80c02388fad14726482e061b8da827";

    fn label(a: &str, entity: &str) -> Label {
        Label {
            address: eth(a),
            entity: entity.into(),
            category: EntityCategory::Bridge,
            claim: Claim::Attribution {
                source: "official".into(),
                confidence: Confidence::High,
                as_of: None,
                url: None,
            },
            note: None,
        }
    }

    fn labels() -> MemoryLabels {
        MemoryLabels::new([
            label(GATEWAY, "Arbitrum One (canonical bridge)"),
            label(INBOX, "Arbitrum One (canonical bridge)"),
            label(ARB_BRIDGE, "Arbitrum One (canonical bridge)"),
            label(NOVA_GATEWAY, "Arbitrum Nova (canonical bridge)"),
        ])
    }

    fn deposit(contract: &str, depositor: &str, recipient: &str, amount: u128) -> BridgeDeposit {
        BridgeDeposit {
            index: 83,
            protocol: BridgeProtocol::Arbitrum,
            contract: eth(contract),
            relay: None,
            depositor: Some(eth(depositor)),
            recipient: recipient.into(),
            token: Some(eth(PENDLE)),
            remote_token: None,
            amount,
            fee: Default::default(),
            arrival: None,
            to_chain: None,
            withdrawal: None,
        }
    }

    fn tx(deposits: Vec<BridgeDeposit>) -> AccountTx {
        AccountTx {
            chain: Chain::Ethereum,
            hash: "0x251b".into(),
            block: None,
            tx_index: 0,
            from: eth(USER),
            to: None,
            success: true,
            fee: 0,
            method: None,
            transfers: Vec::new(),
            bridge_deposits: Some(deposits),
            internal_unlisted: false,
        }
    }

    fn pendle() -> Asset {
        Asset::token(Chain::Ethereum, eth(PENDLE), "PENDLE", 18)
    }

    fn outcome(t: &AccountTx, from: &str, amount: u128) -> BridgeOutcome {
        match_deposit(t, &eth(from), &eth(GATEWAY), &pendle(), amount, &labels())
    }

    #[test]
    fn the_one_deposit_of_the_transfer_is_recorded() {
        let d = deposit(GATEWAY, USER, USER, 100);
        let o = outcome(&tx(vec![d.clone()]), USER, 100);
        assert_eq!(
            o,
            BridgeOutcome::Recorded {
                destination: "Arbitrum One (canonical bridge)".into(),
                destination_claim: label(GATEWAY, "").claim,
                deposit: Box::new(d),
                identical: 0,
            }
        );
    }

    #[test]
    fn another_amount_sender_asset_or_bridge_is_not_this_transfer() {
        let other = "0x0000000000000000000000000000000000000001";
        for (d, why) in [
            (deposit(GATEWAY, USER, USER, 99), "none of"),
            (deposit(GATEWAY, other, USER, 100), "none of"),
            (
                deposit(NOVA_GATEWAY, USER, USER, 100),
                "not by contracts of",
            ),
            // An unlabelled contract emitting the same event is not the bridge.
            (deposit(other, USER, USER, 100), "not by contracts of"),
        ] {
            let o = outcome(&tx(vec![d]), USER, 100);
            let BridgeOutcome::NotRecorded { reason } = o else {
                panic!("{o:?}");
            };
            assert!(reason.contains(why), "{reason}");
        }
        let mut ether = deposit(GATEWAY, USER, USER, 100);
        ether.token = None;
        assert!(matches!(
            outcome(&tx(vec![ether]), USER, 100),
            BridgeOutcome::NotRecorded { .. }
        ));
        let BridgeOutcome::NotRecorded { reason } = outcome(&tx(vec![]), USER, 100) else {
            panic!()
        };
        assert!(reason.contains("no deposit record"), "{reason}");
    }

    #[test]
    fn an_aliased_depositor_is_the_sender() {
        // The Arbitrum bridge names the sender of a contract by its alias.
        let alias = ct_core::l1_to_l2_alias(&eth(USER)).unwrap();
        let mut d = deposit(INBOX, &alias, USER, 100);
        d.token = None;
        d.relay = Some(eth(ARB_BRIDGE));
        let t = tx(vec![d]);
        let o = match_deposit(
            &t,
            &eth(USER),
            &eth(INBOX),
            &Asset::native(Chain::Ethereum),
            100,
            &labels(),
        );
        assert!(matches!(o, BridgeOutcome::Recorded { .. }), "{o:?}");
    }

    #[test]
    fn a_relay_of_another_bridge_is_not_this_bridge() {
        let mut d = deposit(INBOX, USER, USER, 100);
        d.token = None;
        d.relay = Some(eth(NOVA_GATEWAY));
        let o = match_deposit(
            &tx(vec![d]),
            &eth(USER),
            &eth(INBOX),
            &Asset::native(Chain::Ethereum),
            100,
            &labels(),
        );
        assert!(matches!(o, BridgeOutcome::NotRecorded { .. }), "{o:?}");
    }

    #[test]
    fn equal_deposits_to_different_recipients_are_ambiguous() {
        let a = "0x00000000000000000000000000000000000000aa";
        let b = "0x00000000000000000000000000000000000000bb";
        let t = tx(vec![
            deposit(GATEWAY, USER, a, 100),
            deposit(GATEWAY, USER, b, 100),
        ]);
        assert_eq!(
            outcome(&t, USER, 100),
            BridgeOutcome::Ambiguous {
                recipients: vec![a.into(), b.into()]
            }
        );
        // The same recipient twice is one destination.
        let t = tx(vec![
            deposit(GATEWAY, USER, a, 100),
            deposit(GATEWAY, USER, a, 100),
        ]);
        assert!(matches!(
            outcome(&t, USER, 100),
            BridgeOutcome::Recorded { identical: 1, .. }
        ));
    }

    #[test]
    fn a_transaction_read_without_its_records_says_so() {
        let mut t = tx(vec![deposit(GATEWAY, USER, USER, 100)]);
        t.bridge_deposits = None;
        let BridgeOutcome::NotRecorded { reason } = outcome(&t, USER, 100) else {
            panic!()
        };
        assert!(reason.contains("read without"), "{reason}");
    }

    #[test]
    fn a_withdrawal_on_a_rollup_is_matched_like_a_deposit() {
        // OP Mainnet's L2 standard bridge and message passer (one entity), as the
        // `op-stack-l2-bridges` pack labels them.
        let op = |a: &str| Address::parse(Chain::Optimism, a).unwrap();
        const L2_BRIDGE: &str = "0x4200000000000000000000000000000000000010";
        const PASSER: &str = "0x4200000000000000000000000000000000000016";
        let entity = "OP Mainnet (canonical bridge, OP Stack)";
        let mut l = label(L2_BRIDGE, entity);
        l.address = op(L2_BRIDGE);
        let mut p = label(PASSER, entity);
        p.address = op(PASSER);
        let labels = MemoryLabels::new([l, p]);
        let d = BridgeDeposit {
            index: 49,
            protocol: BridgeProtocol::OpStack,
            contract: op(L2_BRIDGE),
            relay: Some(op(PASSER)),
            depositor: Some(op(USER)),
            recipient: USER.into(),
            token: None,
            remote_token: None,
            amount: 100,
            fee: Default::default(),
            arrival: None,
            to_chain: None,
            withdrawal: Some(ct_core::WithdrawalRef {
                chain: Chain::Ethereum,
                contract: "0xbeb5fc579115071764c7423a4f12edde41f106ed".into(),
                id: "0xc6".into(),
                message: None,
            }),
        };
        let mut t = tx(vec![d.clone()]);
        t.chain = Chain::Optimism;
        let native = Asset::native(Chain::Optimism);
        let o = match_deposit(&t, &op(USER), &op(L2_BRIDGE), &native, 100, &labels);
        let BridgeOutcome::Recorded { deposit, .. } = &o else {
            panic!("{o:?}")
        };
        assert_eq!(**deposit, d);
        // A contract's withdrawal names the contract itself: no alias on the way out.
        let alias = ct_core::l1_to_l2_alias(&eth(USER)).unwrap();
        let mut aliased = d;
        aliased.depositor = Some(op(&alias));
        let mut t = tx(vec![aliased]);
        t.chain = Chain::Optimism;
        let o = match_deposit(&t, &op(USER), &op(L2_BRIDGE), &native, 100, &labels);
        assert!(matches!(o, BridgeOutcome::NotRecorded { .. }), "{o:?}");
    }

    #[test]
    fn other_chains_are_not_read() {
        let mut t = tx(vec![]);
        t.chain = Chain::Tron;
        assert!(matches!(
            outcome(&t, USER, 100),
            BridgeOutcome::NotRecorded { .. }
        ));
    }

    /// An ether transfer from `from` to `to` in the test transaction.
    fn ether(from: &str, to: &str, amount: u128) -> ct_core::Transfer {
        let asset = Asset::native(Chain::Ethereum);
        ct_core::Transfer {
            tx_hash: "0x251b".into(),
            index: 0,
            block_height: 1,
            tx_index: 0,
            time: 0,
            from: eth(from),
            to: eth(to),
            amount: ct_core::Amount::new(amount, asset.decimals),
            asset,
            kind: ct_core::TransferKind::Native,
        }
    }

    fn ether_deposit(fee: ct_core::DepositFee) -> BridgeDeposit {
        let mut d = deposit(GATEWAY, USER, USER, 100);
        d.token = None;
        d.fee = fee;
        d
    }

    fn ether_outcome(t: &AccountTx, amount: u128) -> BridgeOutcome {
        let native = Asset::native(Chain::Ethereum);
        match_deposit(t, &eth(USER), &eth(GATEWAY), &native, amount, &labels())
    }

    #[test]
    fn a_stated_fee_is_part_of_the_transfer() {
        let d = ether_deposit(ct_core::DepositFee {
            stated: Some(5),
            ..Default::default()
        });
        let t = tx(vec![d]);
        assert!(matches!(
            ether_outcome(&t, 105),
            BridgeOutcome::Recorded { .. }
        ));
        for amount in [100, 104, 106] {
            assert!(
                matches!(ether_outcome(&t, amount), BridgeOutcome::NotRecorded { .. }),
                "{amount}"
            );
        }
    }

    #[test]
    fn an_unstated_fee_needs_the_one_transfer_and_the_one_record() {
        let d = ether_deposit(ct_core::DepositFee {
            unstated: true,
            ..Default::default()
        });
        let mut t = tx(vec![d.clone()]);
        t.transfers = vec![ether(USER, GATEWAY, 130)];
        assert!(matches!(
            ether_outcome(&t, 130),
            BridgeOutcome::Recorded { .. }
        ));
        // Less than the deposit: not this transfer's.
        assert!(matches!(
            ether_outcome(&t, 99),
            BridgeOutcome::NotRecorded { .. }
        ));
        // Two transfers into the bridge (one to another of its contracts): which paid is
        // not shown.
        t.transfers.push(ether(USER, INBOX, 130));
        let o = ether_outcome(&t, 130);
        let BridgeOutcome::NotRecorded { reason } = &o else {
            panic!("{o:?}")
        };
        assert!(reason.contains("2 transfer(s)"), "{reason}");
        // One transfer, two records it could be.
        let mut t = tx(vec![d.clone(), d]);
        t.transfers = vec![ether(USER, GATEWAY, 300)];
        assert!(matches!(
            ether_outcome(&t, 300),
            BridgeOutcome::NotRecorded { .. }
        ));
    }

    // Hop's ether bridge and DAI bridge (one entity), as the `hop-bridge` pack labels them.
    const HOP_ETH: &str = "0xb8901acb165ed027e32754e0ffe830802919727f";
    const HOP_DAI: &str = "0x3d4cc8a61c7528fd86c55cfe061a78dcba48edd1";
    const ROUTER: &str = "0x86350bde995f5f6a174ddef3cd02f22e44764e41";

    fn hop_labels() -> MemoryLabels {
        MemoryLabels::new([
            label(HOP_ETH, "Hop Protocol (bridge)"),
            label(HOP_DAI, "Hop Protocol (bridge)"),
        ])
    }

    /// Hop's record of `amount` of ether, `fee` of it the relayer's: no depositor named.
    fn hop_record(amount: u128, fee: u128) -> BridgeDeposit {
        BridgeDeposit {
            index: 362,
            protocol: BridgeProtocol::Hop,
            contract: eth(HOP_ETH),
            relay: None,
            depositor: None,
            recipient: USER.into(),
            token: None,
            remote_token: None,
            amount: amount - fee,
            fee: ct_core::DepositFee {
                stated: (fee > 0).then_some(fee),
                ..Default::default()
            },
            arrival: None,
            to_chain: Some(ct_core::ToChain {
                id: 42170,
                contract: None,
            }),
            withdrawal: None,
        }
    }

    fn hop_outcome(t: &AccountTx, from: &str, amount: u128) -> BridgeOutcome {
        let native = Asset::native(Chain::Ethereum);
        match_deposit(t, &eth(from), &eth(HOP_ETH), &native, amount, &hop_labels())
    }

    #[test]
    fn a_record_without_a_depositor_is_paired_by_amount() {
        let mut t = tx(vec![hop_record(100, 10)]);
        t.transfers = vec![ether(USER, HOP_ETH, 100)];
        let o = hop_outcome(&t, USER, 100);
        let BridgeOutcome::Recorded {
            deposit, identical, ..
        } = &o
        else {
            panic!("{o:?}")
        };
        assert_eq!((deposit.depositor.as_ref(), *identical), (None, 0));
        // Whoever sent it: a router passing the caller's ether on.
        let mut t = tx(vec![hop_record(100, 0)]);
        t.transfers = vec![ether(USER, ROUTER, 100), ether(ROUTER, HOP_ETH, 100)];
        assert!(matches!(
            hop_outcome(&t, ROUTER, 100),
            BridgeOutcome::Recorded { .. }
        ));
        // The amount still has to be the record's with its fee.
        let mut t = tx(vec![hop_record(100, 10)]);
        t.transfers = vec![ether(USER, HOP_ETH, 90)];
        assert!(matches!(
            hop_outcome(&t, USER, 90),
            BridgeOutcome::NotRecorded { .. }
        ));
    }

    /// The record of `hop_record`, for `recipient` on chain `chain`.
    fn hop_to(amount: u128, recipient: &str, chain: u64) -> BridgeDeposit {
        let mut d = hop_record(amount, 0);
        d.recipient = recipient.into();
        d.to_chain = Some(ct_core::ToChain {
            id: chain,
            contract: None,
        });
        d
    }

    #[test]
    fn two_records_without_a_depositor_are_paired_by_their_amounts() {
        // A batch of two deposits of ether: each transfer is the record of its amount.
        let other = "0x00000000000000000000000000000000000000aa";
        let mut t = tx(vec![hop_to(100, USER, 10), hop_to(50, other, 8453)]);
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 50)];
        for (from, amount, recipient) in [(USER, 100, USER), (other, 50, other)] {
            let o = hop_outcome(&t, from, amount);
            let BridgeOutcome::Recorded {
                deposit, identical, ..
            } = &o
            else {
                panic!("{o:?}")
            };
            assert_eq!((deposit.recipient.as_str(), *identical), (recipient, 0));
        }
        // Two of the same amount saying the same: identical, either is this transfer's.
        let mut t = tx(vec![hop_to(100, USER, 10), hop_to(100, USER, 10)]);
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 100)];
        assert!(matches!(
            hop_outcome(&t, other, 100),
            BridgeOutcome::Recorded { identical: 1, .. }
        ));
        // Two of the same amount to different recipients, or to different chains: which one
        // is this transfer's is not known.
        for (b, recipients) in [
            (hop_to(100, other, 10), vec![other, USER]),
            (hop_to(100, USER, 8453), vec![USER]),
        ] {
            let mut t = tx(vec![hop_to(100, USER, 10), b]);
            t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 100)];
            assert_eq!(
                hop_outcome(&t, USER, 100),
                BridgeOutcome::Ambiguous {
                    recipients: recipients.into_iter().map(String::from).collect()
                }
            );
        }
        // Two fee splits of one amount differ too.
        let mut t = tx(vec![hop_record(100, 10), hop_record(100, 5)]);
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 100)];
        assert!(matches!(
            hop_outcome(&t, USER, 100),
            BridgeOutcome::Ambiguous { .. }
        ));
    }

    #[test]
    fn records_without_a_depositor_need_as_many_transfers_of_their_amount() {
        let not = |t: &AccountTx, from: &str| {
            let o = hop_outcome(t, from, 100);
            let BridgeOutcome::NotRecorded { reason } = o else {
                panic!("{o:?}")
            };
            reason
        };
        // Two transfers in, of which the record could be either's.
        let other = "0x00000000000000000000000000000000000000aa";
        let mut t = tx(vec![hop_record(100, 0)]);
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 100)];
        let reason = not(&t, USER);
        assert!(
            reason.contains("1 deposit(s)") && reason.contains("2 transfer(s)"),
            "{reason}"
        );
        // One of that amount into another of the bridge's contracts counts too; one of
        // another amount does not.
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_DAI, 100)];
        assert!(not(&t, USER).contains("2 transfer(s)"));
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_DAI, 7)];
        assert!(matches!(
            hop_outcome(&t, USER, 100),
            BridgeOutcome::Recorded { .. }
        ));
        // Two records of the amount, one transfer.
        let mut t = tx(vec![hop_record(100, 0), hop_to(100, other, 10)]);
        t.transfers = vec![ether(USER, HOP_ETH, 100)];
        let reason = not(&t, USER);
        assert!(
            reason.contains("2 deposit(s)") && reason.contains("1 transfer(s)"),
            "{reason}"
        );
        // The transaction's one transfer in is not this one (the transfer was not read).
        let mut t = tx(vec![hop_record(100, 0)]);
        t.transfers = vec![ether(other, HOP_ETH, 100)];
        assert!(not(&t, USER).contains("not among"));
        // Ether moved by contracts not listed: how many went in is not known.
        let mut t = tx(vec![hop_record(100, 0)]);
        t.transfers = vec![ether(USER, HOP_ETH, 100)];
        t.internal_unlisted = true;
        assert!(not(&t, USER).contains("not known"));
        // A record that names neither the depositor nor the fee is no one's.
        let mut t = tx(vec![hop_record(100, 0)]);
        t.bridge_deposits.as_mut().unwrap()[0].fee.unstated = true;
        t.transfers = vec![ether(USER, HOP_ETH, 100)];
        assert!(not(&t, USER).contains("neither"));
        // Records naming the depositor and records naming none of one amount: not decided.
        let mut named = hop_record(100, 0);
        named.depositor = Some(eth(other));
        let mut t = tx(vec![hop_record(100, 0), named]);
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 100)];
        assert!(not(&t, USER).contains("others that do not"));
        // A token transfer does not count for ether, nor a transfer out of the bridge, nor
        // one between its own contracts (a zap passing the caller's funds on).
        let mut t = tx(vec![hop_record(100, 0)]);
        let mut dai = ether(other, HOP_ETH, 100);
        dai.asset = pendle();
        t.transfers = vec![
            ether(USER, HOP_ETH, 100),
            dai,
            ether(HOP_ETH, other, 100),
            ether(HOP_DAI, HOP_ETH, 100),
        ];
        assert!(matches!(
            hop_outcome(&t, USER, 100),
            BridgeOutcome::Recorded { .. }
        ));
    }
}
