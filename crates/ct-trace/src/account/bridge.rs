//! Which deposit a bridge recorded for a transfer into it (ADR-0025, TRACING.md §2).
//!
//! The deposit transaction's receipt holds the bridge contracts' deposit records
//! (`AccountTx::bridge_deposits`): on Ethereum, deposits into the rollups and Polygon; on a
//! rollup, withdrawals to Ethereum (ADR-0027), matched the same way. A record is this transfer's only when it was made by a
//! contract of the same bridge as the address the funds reached (both labelled, same entity),
//! in the same asset and amount, for the same depositor. Records that name no depositor (Hop,
//! Synapse: ADR-0031, ADR-0032) are paired with transfers by amount, only when the
//! transaction's transfers of that amount into the bridge from outside it are as many as the
//! bridge's records of it and the bridge's contracts are seen to pass on what they took; ether
//! is paired with such records of WETH when the bridge's contracts wrapped it. Wormhole's
//! token bridge (ADR-0033) is paired by its own code: its records that name their caller only
//! with as many of that caller's transfers, and ether with its records of WETH by the split its
//! code makes of the ether it is paid. Anything less certain is said, not guessed: several
//! matching records that differ are ambiguous, none is "not recorded".

use std::collections::{BTreeMap, BTreeSet};

use ct_core::{
    AccountTx, Address, Asset, BridgeDeposit, BridgeProtocol, Chain, Confidence, EntityCategory,
    Label, Transfer,
};

use super::report::{BridgeOutcome, Wrap};
use crate::labels::LabelLookup;

/// The bridge label of `a`, if it has one: a label of category bridge that names its bridge
/// (an entity) and is as strong as the trace's stop confidence, as the lead's label must be
/// (TRACING.md §4.5 rule 24). A weaker one does not make a contract part of the bridge.
fn bridge_label(labels: &dyn LabelLookup, a: &Address, stop: Confidence) -> Option<Label> {
    labels.lookup(a).filter(|l| {
        l.category == EntityCategory::Bridge && !l.entity.is_empty() && l.claim.confidence() >= stop
    })
}

/// Whether the record names `from` as its depositor: as it is, or (a deposit from Ethereum
/// into Arbitrum or an OP Stack chain) as those chains alias an Ethereum contract. A record
/// that names none could be anyone's: the rule for such records decides (in
/// [`match_deposit`]).
fn by(d: &BridgeDeposit, from: &Address) -> bool {
    let Some(depositor) = &d.depositor else {
        return true;
    };
    depositor == from
        || (d.withdrawal.is_none()
            && !is_wormhole(d)
            && ct_core::l1_to_l2_alias(from).as_deref() == Some(depositor.as_str()))
}

/// A record of Wormhole's token bridge (ADR-0033).
fn is_wormhole(d: &BridgeDeposit) -> bool {
    matches!(
        d.protocol,
        BridgeProtocol::Wormhole | BridgeProtocol::WormholeWithPayload
    )
}

/// Wormhole's units are 10^10 wei of ether (8 decimals): its token bridge sends the rest of
/// the ether it is paid back to its caller (ADR-0033).
const WORMHOLE_UNIT_WEI: u128 = 10_000_000_000;

/// Whether two records say the same about a deposit: all but their position in the
/// receipt and what each is known by on the other chain (the transaction it derives there, a
/// withdrawal's id, a Wormhole message's sequence), which identical deposits do not share.
/// Which of them a transfer paid is then not known: the record kept is one of them, and no
/// arrival is read for it (`read_arrivals`).
fn alike(a: &BridgeDeposit, b: &BridgeDeposit) -> bool {
    let key = |d: &BridgeDeposit| {
        let mut k = BridgeDeposit {
            index: 0,
            withdrawal: None,
            arrival: None,
            ..d.clone()
        };
        if let Some(w) = &mut k.wormhole {
            w.sequence = 0;
        }
        k
    };
    key(a) == key(b)
}

/// What pairing by amount reads (ADR-0031, ADR-0032): the transaction, the bridge entity's
/// records in it, and which addresses are the entity's contracts.
struct Entity<'a> {
    tx: &'a AccountTx,
    name: &'a str,
    records: &'a [&'a BridgeDeposit],
    same: &'a dyn Fn(&Address) -> bool,
}

impl<'a> Entity<'a> {
    /// The entity's records of `token` that cover `k` (the amount with its stated fee), when
    /// they can be paired by amount: none names a depositor, and each states its fee.
    fn unnamed(&self, token: &Option<Address>, k: u128) -> Result<Vec<&'a BridgeDeposit>, String> {
        let records: Vec<&BridgeDeposit> = self
            .records
            .iter()
            .copied()
            .filter(|d| d.token == *token && d.fee.covers(d.amount, k))
            .collect();
        if records
            .iter()
            .any(|d| d.depositor.is_none() && d.fee.unstated)
        {
            return Err(format!(
                "a record of {} names neither the depositor nor the fee: which transfer paid \
                 it is not shown",
                self.name
            ));
        }
        if records.iter().any(|d| d.depositor.is_some()) {
            return Err(format!(
                "{} recorded deposits of this amount of the asset in the transaction that name \
                 the depositor and others that do not: which is this transfer's is not shown",
                self.name
            ));
        }
        Ok(records)
    }

    /// The transaction's transfers of `token`, of amount `k`, into the entity's contracts
    /// from an address that is not one of them.
    fn into(&self, token: &Option<Address>, k: u128) -> Vec<&'a Transfer> {
        let same = self.same;
        self.tx
            .transfers
            .iter()
            .filter(|t| {
                t.asset.contract == *token && t.amount.raw == k && same(&t.to) && !same(&t.from)
            })
            .collect()
    }

    /// Why the entity's contracts are not seen to pass on what they took of `token` in the
    /// transaction (ADR-0032 point 2), if they are not. Its recording contracts (those that
    /// made its records of `token`) each received, amount for amount, what their records of it
    /// take (amount and stated fee), and sent none of it to its contracts; each of its other
    /// contracts passed on what it received, in order: each transfer out is of an amount it
    /// received earlier in the transaction and had not yet passed on, and it kept nothing.
    /// Order is the transaction's own (log index for tokens and WETH's wraps, call order for
    /// ether). A transfer to itself moves nothing and is not counted (as the trace skips it).
    /// Followed back, every record's amount then came from its own transfer into the entity
    /// from outside it.
    fn passes_on(&self, token: &Option<Address>) -> Result<(), String> {
        let same = self.same;
        let name = self.name;
        let mut moves: Vec<&Transfer> = self
            .tx
            .transfers
            .iter()
            .filter(|t| {
                t.asset.contract == *token && t.from != t.to && (same(&t.from) || same(&t.to))
            })
            .collect();
        moves.sort_by_key(|t| t.index);
        let recording: BTreeSet<&Address> = self
            .records
            .iter()
            .filter(|d| d.token == *token)
            .map(|d| &d.contract)
            .collect();
        if let Some(t) = moves
            .iter()
            .find(|t| recording.contains(&t.from) && same(&t.to))
        {
            return Err(format!(
                "{name}'s contract {}, which made a record of the asset, sent some of it to its \
                 contract {} in the transaction: what paid the records is not shown",
                t.from, t.to
            ));
        }
        for c in &recording {
            let mut owed = Vec::new();
            for d in self
                .records
                .iter()
                .filter(|d| d.contract == **c && d.token == *token)
            {
                let take = d.amount.checked_add(d.fee.stated.unwrap_or(0));
                match take.filter(|_| !d.fee.unstated) {
                    Some(x) => owed.push(x),
                    None => {
                        return Err(format!(
                            "{name}'s contract {c} made a record of the asset that does not \
                             state what it took: what paid its records is not shown"
                        ));
                    }
                }
            }
            let mut paid: Vec<u128> = moves
                .iter()
                .filter(|t| t.to == **c)
                .map(|t| t.amount.raw)
                .collect();
            owed.sort_unstable();
            paid.sort_unstable();
            if owed != paid {
                return Err(format!(
                    "{name}'s contract {c} made {} record(s) of the asset and received {} \
                     transfer(s) of it in the transaction, not one of each record's amount: what \
                     paid its records is not shown",
                    owed.len(),
                    paid.len()
                ));
            }
        }
        let mut held: BTreeMap<&Address, Vec<u128>> = BTreeMap::new();
        for t in &moves {
            if same(&t.from) && !recording.contains(&t.from) {
                let h = held.entry(&t.from).or_default();
                match h.iter().position(|a| *a == t.amount.raw) {
                    Some(i) => {
                        h.swap_remove(i);
                    }
                    None => {
                        return Err(format!(
                            "{name}'s contract {}, which made no record of the asset, did not \
                             pass on what it received of it: it sent an amount it had not \
                             received before in the transaction (from a balance it held): what \
                             paid the records is not shown",
                            t.from
                        ));
                    }
                }
            }
            if same(&t.to) && !recording.contains(&t.to) {
                held.entry(&t.to).or_default().push(t.amount.raw);
            }
        }
        if let Some((c, _)) = held.iter().find(|(_, h)| !h.is_empty()) {
            return Err(format!(
                "{name}'s contract {c}, which made no record of the asset, did not pass on all it \
                 received of it in the transaction: what paid the records is not shown"
            ));
        }
        Ok(())
    }

    /// The entity's records of the asset (`token`) that a transfer of `k` from `from` to its
    /// contract `bridge` could have paid, paired by amount (ADR-0031, ADR-0032 point 2).
    fn by_amount(
        &self,
        from: &Address,
        bridge: &Address,
        token: &Option<Address>,
        k: u128,
    ) -> Result<Vec<&'a BridgeDeposit>, String> {
        let records = self.unnamed(token, k)?;
        let chain = self.tx.chain.display_name();
        if token.is_none() && self.tx.internal_unlisted {
            return Err(format!(
                "{}'s record does not name the depositor, and the source lists no ether moved \
                 by contracts on {chain}: how many transfers of the amount went into it is not \
                 known",
                self.name
            ));
        }
        let into = self.into(token, k);
        if !into.iter().any(|t| t.from == *from && t.to == *bridge) {
            return Err(format!(
                "{}'s record does not name the depositor, and this transfer is not among the \
                 transaction's transfers of the asset into it from outside it",
                self.name
            ));
        }
        if into.len() != records.len() {
            return Err(format!(
                "{} recorded {} deposit(s) of this amount of the asset in the transaction, not \
                 naming the depositor, and the transaction made {} transfer(s) of that amount \
                 into it from outside it: a record that does not name the depositor is paired \
                 with a transfer only when there are as many of each",
                self.name,
                records.len(),
                into.len()
            ));
        }
        self.passes_on(token)?;
        Ok(records)
    }

    /// The entity's records of WETH that a transfer of `k` ether from `from` to its contract
    /// `bridge` paid once its contracts wrapped it (ADR-0032 point 3), and the wrap.
    fn wrapped(
        &self,
        from: &Address,
        bridge: &Address,
        weth: &Address,
        k: u128,
    ) -> Result<(Vec<&'a BridgeDeposit>, Wrap), String> {
        let same = self.same;
        let token = Some(weth.clone());
        let records = self.unnamed(&token, k)?;
        let name = self.name;
        if self.tx.internal_unlisted {
            return Err(format!(
                "{name}'s record is of WETH and does not name the depositor, and the source \
                 lists no ether moved by contracts on {}: whether its contracts wrapped this \
                 ether is not known",
                self.tx.chain.display_name()
            ));
        }
        if same(weth) {
            return Err(format!(
                "{name}'s record is of WETH, and the WETH contract is labelled as one of its \
                 contracts: not paired"
            ));
        }
        let ether = self.into(&None, k);
        if !ether.iter().any(|t| t.from == *from && t.to == *bridge) {
            return Err(format!(
                "{name}'s record is of WETH and does not name the depositor, and this transfer \
                 is not among the transaction's transfers of ether into it from outside it"
            ));
        }
        // WETH9's `Deposit(dst, wad)`, which the reader lists as WETH moved from the WETH
        // contract to `dst` (it never sends WETH of its own).
        let wraps: Vec<&Transfer> = self
            .tx
            .transfers
            .iter()
            .filter(|t| {
                t.asset.contract == token && t.from == *weth && t.amount.raw == k && same(&t.to)
            })
            .collect();
        if wraps.len() != ether.len() {
            return Err(format!(
                "{name}'s record is of WETH, and its contracts were credited {} wrap(s) of this \
                 amount of ether in the transaction, which made {} transfer(s) of that amount \
                 of ether into it from outside it: ether is paired with a wrap only when there \
                 are as many of each",
                wraps.len(),
                ether.len()
            ));
        }
        // WETH9's `deposit` credits its caller exactly the ether it is paid in that call. The
        // ether a credited contract paid is followed back to the traced transfer only as an
        // intermediary's (`passes_on`), which a contract recording ether is not.
        for c in wraps.iter().map(|t| &t.to).collect::<BTreeSet<_>>() {
            if self
                .records
                .iter()
                .any(|d| d.token.is_none() && d.contract == *c)
            {
                return Err(format!(
                    "{name}'s contract {c} was credited a wrap of this amount and also recorded \
                     a deposit of ether in the transaction: whether the ether it wrapped is this \
                     transfer's is not shown"
                ));
            }
            let credited = wraps.iter().filter(|t| t.to == *c).count();
            let paid = self
                .tx
                .transfers
                .iter()
                .filter(|t| {
                    t.asset.contract.is_none() && t.from == *c && t.to == *weth && t.amount.raw == k
                })
                .count();
            if paid < credited {
                return Err(format!(
                    "{name}'s contract {c} was credited {credited} wrap(s) of this amount and \
                     paid the WETH contract {paid} transfer(s) of that amount of ether in the \
                     transaction: what it wrapped is not shown"
                ));
            }
        }
        self.passes_on(&None)?;
        let into = self.into(&token, k);
        if into.len() != records.len() {
            return Err(format!(
                "{name} recorded {} deposit(s) of this amount of WETH in the transaction, not \
                 naming the depositor, and the transaction made {} transfer(s) of that amount \
                 of WETH into it from outside it (its wraps among them): a record that does \
                 not name the depositor is paired only when there are as many of each",
                records.len(),
                into.len()
            ));
        }
        self.passes_on(&token)?;
        let first = wraps[0];
        Ok((
            records,
            Wrap {
                weth: weth.clone(),
                index: first.index,
                credited: first.to.clone(),
                others: (wraps.len() - 1) as u32,
                returned: None,
                message_fee: None,
            },
        ))
    }

    /// Wormhole's records of `token` that name their depositor (`TransferWithPayload`, ADR-0033)
    /// which a transfer of `k` from `from` to the entity's contract `bridge` could have paid:
    /// those naming `from`, only when `from`'s transfers of that amount of the asset into the
    /// entity from outside it are as many, every record of that amount names its depositor, the
    /// transaction's transfers of the amount into the entity are as many as its records of it,
    /// and its contracts pass on what they took (exact intake).
    fn named(
        &self,
        from: &Address,
        bridge: &Address,
        token: &Option<Address>,
        k: u128,
    ) -> Result<Vec<&'a BridgeDeposit>, String> {
        let name = self.name;
        let records: Vec<&BridgeDeposit> = self
            .records
            .iter()
            .copied()
            .filter(|d| d.token == *token && d.fee.covers(d.amount, k))
            .collect();
        if records.iter().any(|d| d.depositor.is_none()) {
            return Err(format!(
                "{name} recorded deposits of this amount of the asset in the transaction that name \
                 the depositor and others that do not: which is this transfer's is not shown"
            ));
        }
        let mine: Vec<&BridgeDeposit> = records
            .iter()
            .copied()
            .filter(|d| d.depositor.as_ref() == Some(from))
            .collect();
        let into = self.into(token, k);
        if !into.iter().any(|t| t.from == *from && t.to == *bridge) {
            return Err(format!(
                "this transfer is not among the transaction's transfers of the asset into {name} \
                 from outside it"
            ));
        }
        let own = into.iter().filter(|t| t.from == *from).count();
        if own != mine.len() {
            return Err(format!(
                "{name} recorded {} deposit(s) of this amount of the asset naming this sender as \
                 its depositor, and the sender made {own} transfer(s) of that amount into it in \
                 the transaction: a record is paired with a transfer only when there are as many \
                 of each",
                mine.len()
            ));
        }
        if into.len() != records.len() {
            return Err(format!(
                "{name} recorded {} deposit(s) of this amount of the asset in the transaction, and \
                 the transaction made {} transfer(s) of that amount into it from outside it: a \
                 record is paired with a transfer only when there are as many of each",
                records.len(),
                into.len()
            ));
        }
        self.passes_on(token)?;
        Ok(mine)
    }

    /// Wormhole's records of WETH that a transfer of `k` ether from `from` to its token bridge
    /// `bridge` paid (ADR-0033), and the wrap. The token bridge's code takes the core's message
    /// fee `f` (read from the core at the block) out of the ether it is paid, sends the part of
    /// the rest below Wormhole's units back to its caller, wraps the rest, `w`, as WETH and
    /// records that; ether of exactly `f` is the fee alone, passed on to the core. Paired only
    /// when every move of ether into and out of the token bridge in the transaction is one of
    /// those its code makes for the ether paid into it (whatever their order), WETH credited the
    /// token bridge exactly the wraps that calls for, and the records of `w` of WETH are paired
    /// as other records are: by depositor for those that name it, else by amount.
    fn wormhole_ether(
        &self,
        from: &Address,
        bridge: &Address,
        weth: &Address,
        k: u128,
    ) -> Result<(Vec<&'a BridgeDeposit>, Wrap), String> {
        let name = self.name;
        let same = self.same;
        let chain = self.tx.chain.display_name();
        let wormhole: Vec<&BridgeDeposit> = self
            .records
            .iter()
            .copied()
            .filter(|d| is_wormhole(d))
            .collect();
        let tb = &wormhole[0].contract;
        if wormhole.iter().any(|d| d.contract != *tb) {
            return Err(format!(
                "{name}'s records in the transaction were made by more than one contract: not \
                 paired"
            ));
        }
        if bridge != tb {
            return Err(format!(
                "{name}'s records are its token bridge's ({tb}), which wraps the ether paid into \
                 it; this ether went to {bridge}, another of its contracts: not paired"
            ));
        }
        if self.tx.internal_unlisted {
            return Err(format!(
                "the source lists no ether moved by contracts on {chain}: whether {name}'s token \
                 bridge wrapped this ether is not known"
            ));
        }
        if same(weth) {
            return Err(format!(
                "{name}'s records are of WETH, and the WETH contract is labelled as one of its \
                 contracts: not paired"
            ));
        }
        let fees: BTreeSet<Option<u128>> = wormhole
            .iter()
            .map(|d| d.wormhole.as_ref().and_then(|w| w.message_fee))
            .collect();
        let fees: Vec<Option<u128>> = fees.into_iter().collect();
        let (Some(core), [Some(f)]) = (wormhole[0].relay.clone(), &fees[..]) else {
            return Err(format!(
                "the message fee of {name}'s core contract at the block was not read the same \
                 before the block and after it: how much of the ether the token bridge passed \
                 on to it is not known"
            ));
        };
        let f = *f;
        // The split of `a` wei paid into the token bridge: (sent back, wrapped), or `None`
        // for too little to wrap (ether of exactly the fee is told apart before it).
        let split = |a: u128| -> Option<(u128, u128)> {
            let net = a.checked_sub(f)?;
            let r = net % WORMHOLE_UNIT_WEI;
            (net > r).then_some((r, net - r))
        };
        let moves: Vec<&Transfer> = self
            .tx
            .transfers
            .iter()
            .filter(|t| {
                t.asset.contract.is_none() && t.from != t.to && (t.from == *tb || t.to == *tb)
            })
            .collect();
        let mut expected: Vec<(&Address, u128)> = Vec::new();
        let mut wraps: Vec<u128> = Vec::new();
        for t in moves.iter().filter(|t| t.to == *tb) {
            if same(&t.from) {
                return Err(format!(
                    "{name}'s contract {} sent ether to its token bridge in the transaction: how \
                     the token bridge's ether was used is not shown",
                    t.from
                ));
            }
            let a = t.amount.raw;
            if f > 0 && a == f {
                expected.push((&core, f));
                continue;
            }
            let Some((r, w)) = split(a) else {
                return Err(format!(
                    "{name}'s token bridge was paid {a} wei by {} in the transaction, which it \
                     does not wrap (not more than one of Wormhole's units, 10^10 wei, beyond the \
                     core's message fee of {f} wei): how its ether was used is not shown",
                    t.from
                ));
            };
            if r > 0 {
                expected.push((&t.from, r));
            }
            expected.push((weth, w));
            if f > 0 {
                expected.push((&core, f));
            }
            wraps.push(w);
        }
        let mut sent: Vec<(&Address, u128)> = moves
            .iter()
            .filter(|t| t.from == *tb)
            .map(|t| (&t.to, t.amount.raw))
            .collect();
        expected.sort_unstable();
        sent.sort_unstable();
        if expected != sent {
            return Err(format!(
                "{name}'s token bridge's moves of ether in the transaction are not those its code \
                 makes for the ether paid into it (to each caller the part below Wormhole's \
                 units of 10^10 wei, the core's message fee of {f} wei to the core, the rest to \
                 WETH): how its ether was used is not shown"
            ));
        }
        // WETH9's `Deposit(dst, wad)`, which the reader lists as WETH moved from the WETH
        // contract to `dst` (it never sends WETH of its own).
        let token = Some(weth.clone());
        let credits: Vec<&Transfer> = self
            .tx
            .transfers
            .iter()
            .filter(|t| t.asset.contract == token && t.from == *weth && same(&t.to))
            .collect();
        let mut credited: Vec<u128> = credits.iter().map(|t| t.amount.raw).collect();
        credited.sort_unstable();
        wraps.sort_unstable();
        if credited != wraps || credits.iter().any(|t| t.to != *tb) {
            return Err(format!(
                "{name}'s contracts were credited {} wrap(s) by WETH in the transaction, not the \
                 {} its token bridge's code makes of the ether paid into it, of the same amounts: \
                 what it wrapped is not shown",
                credits.len(),
                wraps.len()
            ));
        }
        // Every transfer into the token bridge was split above, so this one, once among them,
        // is either the fee alone or split, and its wrap was credited.
        if !moves
            .iter()
            .any(|t| t.from == *from && t.to == *tb && t.amount.raw == k)
        {
            return Err(format!(
                "this transfer is not among the transaction's transfers of ether into {name}'s \
                 token bridge: not paired"
            ));
        }
        if f > 0 && k == f {
            return Err(format!(
                "this ether is the message fee of {name}'s core contract at the block ({f} wei, \
                 read from it), which the token bridge passed on to the core, as it does with a \
                 message it publishes: not a deposit"
            ));
        }
        let (r, w) = split(k).expect("each ether paid into the token bridge is split above");
        let records: Vec<&BridgeDeposit> = wormhole
            .iter()
            .copied()
            .filter(|d| d.token == token && d.fee.covers(d.amount, w))
            .collect();
        let wrapped = if r > 0 {
            format!("{name}'s token bridge sent {r} wei of this ether back and wrapped {w} wei")
        } else {
            format!("{name}'s token bridge wrapped {w} wei of this ether")
        };
        if records.is_empty() {
            return Err(format!(
                "{wrapped} as WETH, and none of its records in the transaction is of that amount \
                 of WETH (with its fee)"
            ));
        }
        let into = self.into(&token, w);
        let paired = if records.iter().any(|d| d.depositor.is_some()) {
            if records.iter().any(|d| d.depositor.is_none()) {
                return Err(format!(
                    "{wrapped} as WETH, and {name} recorded deposits of that amount of WETH that \
                     name the depositor and others that do not: which is this transfer's is not \
                     shown"
                ));
            }
            let mine: Vec<&BridgeDeposit> = records
                .iter()
                .copied()
                .filter(|d| d.depositor.as_ref() == Some(from))
                .collect();
            let wrapped_for = self
                .tx
                .transfers
                .iter()
                .filter(|t| {
                    t.asset.contract.is_none()
                        && t.from == *from
                        && t.to == *tb
                        && split(t.amount.raw).map(|s| s.1) == Some(w)
                })
                .count();
            let own = into.iter().filter(|t| t.from == *from).count() + wrapped_for;
            if own != mine.len() {
                return Err(format!(
                    "{wrapped} as WETH, and {name} recorded {} deposit(s) of that amount of WETH \
                     naming this sender as its depositor, which paid it {own} such amount(s) of \
                     ether or WETH in the transaction: a record is paired only when there are as \
                     many of each",
                    mine.len()
                ));
            }
            mine
        } else {
            records.clone()
        };
        if into.len() != records.len() {
            return Err(format!(
                "{wrapped} as WETH, and {name} recorded {} deposit(s) of that amount of WETH in \
                 the transaction, which made {} transfer(s) of that amount of WETH into it from \
                 outside it (its wraps among them): a record is paired only when there are as \
                 many of each",
                records.len(),
                into.len()
            ));
        }
        self.passes_on(&token)?;
        let mine: Vec<&&Transfer> = credits.iter().filter(|t| t.amount.raw == w).collect();
        let first = mine
            .iter()
            .min_by_key(|t| t.index)
            .expect("this transfer's wrap of w is among the credits, checked above");
        Ok((
            paired,
            Wrap {
                weth: weth.clone(),
                index: first.index,
                credited: tb.clone(),
                others: (mine.len() - 1) as u32,
                returned: (r > 0).then_some(r),
                message_fee: (f > 0).then_some(f),
            },
        ))
    }
}

/// The chain's WETH9, whose wraps the reader lists (`ct_providers::Network::weth9`).
fn weth9(chain: Chain) -> Option<Address> {
    let w = ct_providers::Network::of(chain)?.weth9?;
    Address::parse(chain, w).ok()
}

/// The deposit the bridge recorded for `transfer_amount` of `asset` sent by `from` to
/// `bridge` in `tx`. Bridge labels count only at `stop` confidence or above (the trace's stop
/// confidence).
pub fn match_deposit(
    tx: &AccountTx,
    from: &Address,
    bridge: &Address,
    asset: &Asset,
    transfer_amount: u128,
    labels: &dyn LabelLookup,
    stop: Confidence,
) -> BridgeOutcome {
    let not = |reason: String| BridgeOutcome::NotRecorded { reason };
    if tx.chain != Chain::Ethereum && !Chain::ROLLUPS.contains(&tx.chain) {
        return not(format!(
            "bridge records are not read on {}",
            tx.chain.display_name()
        ));
    }
    let Some(target) = bridge_label(labels, bridge, stop) else {
        let unnamed = labels
            .lookup(bridge)
            .is_some_and(|l| l.category == EntityCategory::Bridge && l.entity.is_empty());
        return not(if unnamed {
            format!(
                "{bridge}'s bridge label names no bridge (its entity is empty): which contracts \
                 are the same bridge, and so which records are its, is not known"
            )
        } else {
            format!("{bridge} is not a labelled bridge")
        });
    };
    let Some(deposits) = &tx.bridge_deposits else {
        return not(
            "the transaction was read without its deposit records (read again to see them)".into(),
        );
    };
    let same =
        |a: &Address| bridge_label(labels, a, stop).is_some_and(|l| l.entity == target.entity);
    let of_bridge: Vec<&BridgeDeposit> = deposits
        .iter()
        .filter(|d| same(&d.contract) && d.relay.as_ref().is_none_or(same))
        .collect();
    let entity = Entity {
        tx,
        name: &target.entity,
        records: &of_bridge,
        same: &same,
    };
    // The transfer paid for the record: its amount, plus the fee the record states; or at
    // least its amount where the bridge's fee is not stated (ADR-0028).
    let mut matching: Vec<&BridgeDeposit> = of_bridge
        .iter()
        .copied()
        .filter(|d| {
            d.token == asset.contract && d.fee.covers(d.amount, transfer_amount) && by(d, from)
        })
        .collect();
    // A record that does not name the depositor (ADR-0031) is paired with a transfer by its
    // amount. The bridge takes each such record's amount (with its stated fee) from its caller
    // in one transfer, in the call that records it. So when the transaction's transfers of
    // that amount of the asset into the bridge from outside it are as many as the bridge's
    // records of it, and the bridge's contracts are seen to pass on what they took (ADR-0032),
    // each record has its own transfer among them, and this transfer, one of them, paid for one
    // of the records: which one, only if they say the same (below).
    if matching.iter().any(|d| d.depositor.is_none()) {
        match entity.by_amount(from, bridge, &asset.contract, transfer_amount) {
            Ok(records) => matching = records,
            Err(reason) => return not(reason),
        }
    }
    // Wormhole's records that name their depositor: by depositor and count (ADR-0033).
    if matching
        .iter()
        .any(|d| is_wormhole(d) && d.depositor.is_some())
    {
        match entity.named(from, bridge, &asset.contract, transfer_amount) {
            Ok(records) => matching = records,
            Err(reason) => return not(reason),
        }
    }
    // Ether into a bridge that records WETH (Synapse): its contract wrapped the ether first
    // (ADR-0032 point 3). Wormhole's token bridge wraps by its own split (ADR-0033).
    let weth = weth9(tx.chain).filter(|_| asset.contract.is_none());
    let mut wrap = None;
    if let Some(weth) = &weth
        && matching.is_empty()
        && of_bridge.iter().any(|d| is_wormhole(d))
    {
        match entity.wormhole_ether(from, bridge, weth, transfer_amount) {
            Ok((records, w)) => {
                matching = records;
                wrap = Some(Box::new(w));
            }
            Err(reason) => return not(reason),
        }
    } else if let Some(weth) = &weth
        && matching.is_empty()
        && of_bridge.iter().any(|d| {
            d.token.as_ref() == Some(weth)
                && d.depositor.is_none()
                && d.fee.covers(d.amount, transfer_amount)
        })
    {
        match entity.wrapped(from, bridge, weth, transfer_amount) {
            Ok((records, w)) => {
                matching = records;
                wrap = Some(Box::new(w));
            }
            Err(reason) => return not(reason),
        }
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
        let in_asset = |d: &&BridgeDeposit| {
            d.token == asset.contract || (weth.is_some() && d.token.as_ref() == weth.as_ref())
        };
        return not(match (deposits.len(), of_bridge.len()) {
            (0, _) => "the transaction has no deposit record this app reads (a bridge, a \
                       version of one or a method it does not decode, or not a deposit)"
                .into(),
            (n, 0) => format!(
                "the transaction's {n} deposit record(s) are not by contracts of {}",
                target.entity
            ),
            (_, n) if !of_bridge.iter().any(in_asset) => format!(
                "{}'s {n} deposit record(s) in the transaction that this app read are all of \
                 another asset than this transfer's: a deposit of funds converted first (a swap) \
                 is not paired with the transfer",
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
    // (recipient, chain, token, amount, fee, the swap asked there). Which of them it is stays unknown: they differ
    // only in their position and what the other chain knows each by, so no arrival is read
    // for them (`read_arrivals`).
    if matching.iter().any(|d| !alike(d, first)) {
        let mut recipients: Vec<String> = matching.iter().map(|d| d.recipient.clone()).collect();
        recipients.sort();
        recipients.dedup();
        return BridgeOutcome::Ambiguous { recipients };
    }
    // The label of the contract that recorded it says where the bridge leads.
    let recorder = bridge_label(labels, &first.contract, stop).expect("checked above");
    BridgeOutcome::Recorded {
        destination: recorder.entity,
        destination_claim: recorder.claim,
        deposit: Box::new((*first).clone()),
        identical: (matching.len() - 1) as u32,
        wrap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::labels::MemoryLabels;
    use ct_core::{BridgeProtocol, Claim, Confidence};

    /// At the default stop confidence (Medium).
    fn match_deposit(
        tx: &AccountTx,
        from: &Address,
        bridge: &Address,
        asset: &Asset,
        transfer_amount: u128,
        labels: &dyn LabelLookup,
    ) -> BridgeOutcome {
        super::match_deposit(
            tx,
            from,
            bridge,
            asset,
            transfer_amount,
            labels,
            Confidence::Medium,
        )
    }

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
            swap: None,
            wormhole: None,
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
                wrap: None,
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

    /// A contract whose bridge label is weaker than the trace's stop confidence is not part of
    /// the bridge: its records are not the bridge's, as its label would not end a trace there.
    #[test]
    fn a_contract_labelled_below_the_stop_confidence_is_not_the_bridge() {
        let mut weak = label(INBOX, "Arbitrum One (canonical bridge)");
        weak.claim = Claim::Attribution {
            source: "official".into(),
            confidence: Confidence::Low,
            as_of: None,
            url: None,
        };
        let labels = MemoryLabels::new([label(GATEWAY, "Arbitrum One (canonical bridge)"), weak]);
        let o = match_deposit(
            &tx(vec![deposit(INBOX, USER, USER, 100)]),
            &eth(USER),
            &eth(GATEWAY),
            &pendle(),
            100,
            &labels,
        );
        let BridgeOutcome::NotRecorded { reason } = o else {
            panic!("{o:?}");
        };
        assert!(reason.contains("are not by contracts of"), "{reason}");
    }

    /// A bridge label that names no bridge cannot say which contracts are the same bridge.
    #[test]
    fn a_bridge_label_without_an_entity_says_why_nothing_is_read() {
        let labels = MemoryLabels::new([label(GATEWAY, "")]);
        let o = match_deposit(
            &tx(vec![deposit(GATEWAY, USER, USER, 100)]),
            &eth(USER),
            &eth(GATEWAY),
            &pendle(),
            100,
            &labels,
        );
        let BridgeOutcome::NotRecorded { reason } = o else {
            panic!("{o:?}");
        };
        assert!(
            reason.contains("names no bridge (its entity is empty)"),
            "{reason}"
        );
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
            swap: None,
            wormhole: None,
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
                numbering: Default::default(),
            }),
            withdrawal: None,
            swap: None,
            wormhole: None,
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
            numbering: Default::default(),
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
        // So do two asking for different swaps there (ADR-0032), or one for none.
        let ask = |min_out: &str| {
            let mut d = hop_to(100, USER, 10);
            d.swap = Some(ct_core::SwapAsk {
                indexes: None,
                min_out: min_out.into(),
                deadline: "9".into(),
            });
            d
        };
        for b in [ask("6"), hop_to(100, USER, 10)] {
            let mut t = tx(vec![ask("5"), b]);
            t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 100)];
            assert_eq!(
                hop_outcome(&t, USER, 100),
                BridgeOutcome::Ambiguous {
                    recipients: vec![USER.into()]
                }
            );
        }
        let mut t = tx(vec![ask("5"), ask("5")]);
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 100)];
        assert!(matches!(
            hop_outcome(&t, USER, 100),
            BridgeOutcome::Recorded { identical: 1, .. }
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
        // One of that amount into another of the bridge's contracts counts too.
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_DAI, 100)];
        assert!(not(&t, USER).contains("2 transfer(s)"));
        // One of another amount into the contract that recorded: it took more than its records.
        t.transfers = vec![ether(USER, HOP_ETH, 100), ether(other, HOP_ETH, 7)];
        assert!(not(&t, USER).contains("not one of each"));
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
        // A token transfer does not count for ether, nor a transfer out of the bridge.
        let mut t = tx(vec![hop_record(100, 0)]);
        let mut dai = ether(other, HOP_ETH, 100);
        dai.asset = pendle();
        t.transfers = vec![ether(USER, HOP_ETH, 100), dai, ether(HOP_ETH, other, 100)];
        assert!(matches!(
            hop_outcome(&t, USER, 100),
            BridgeOutcome::Recorded { .. }
        ));
        // Nor one between its own contracts (ADR-0032): here one of them paid the recording
        // contract from what it held, which then took more than its record.
        t.transfers.push(ether(HOP_DAI, HOP_ETH, 100));
        assert!(not(&t, USER).contains("not one of each"));
    }

    /// The transfer of `amount` of the bridge's contract `bridge` paid, sent by `from`, read
    /// with the Hop labels.
    fn hop_into(t: &AccountTx, from: &str, bridge: &str, amount: u128) -> BridgeOutcome {
        let native = Asset::native(Chain::Ethereum);
        match_deposit(t, &eth(from), &eth(bridge), &native, amount, &hop_labels())
    }

    #[test]
    fn a_contract_of_the_bridge_passing_on_what_it_took_is_followed() {
        // The sender's ether into a zap of the bridge (here its DAI bridge), which passes it on
        // to the contract that records it: the sender's transfer is the one paired.
        let other = "0x00000000000000000000000000000000000000aa";
        let mut t = tx(vec![hop_record(100, 0)]);
        t.transfers = vec![ether(USER, HOP_DAI, 100), ether(HOP_DAI, HOP_ETH, 100)];
        assert!(matches!(
            hop_into(&t, USER, HOP_DAI, 100),
            BridgeOutcome::Recorded { .. }
        ));
        // A transfer to itself on the way moves nothing (a router calling itself with the
        // ether), nor does one by the recording contract count as its intake.
        t.transfers.insert(1, ether(HOP_DAI, HOP_DAI, 100));
        assert!(matches!(
            hop_into(&t, USER, HOP_DAI, 100),
            BridgeOutcome::Recorded { .. }
        ));
        let mut u = tx(vec![hop_record(100, 0)]);
        u.transfers = vec![
            ether(USER, HOP_DAI, 100),
            ether(HOP_DAI, other, 100),
            ether(HOP_ETH, HOP_ETH, 100),
        ];
        let o = hop_into(&u, USER, HOP_DAI, 100);
        let BridgeOutcome::NotRecorded { reason } = &o else {
            panic!("{o:?}")
        };
        assert!(reason.contains("received 0"), "{reason}");
        // Paid from what it held, and refilled by the sender later in the transaction: the
        // amounts agree, the order does not.
        let mut u = tx(vec![hop_record(100, 0)]);
        let (mut first, mut then) = (ether(HOP_DAI, HOP_ETH, 100), ether(USER, HOP_DAI, 100));
        (first.index, then.index) = (1, 2);
        u.transfers = vec![then, first];
        let o = hop_into(&u, USER, HOP_DAI, 100);
        let BridgeOutcome::NotRecorded { reason } = &o else {
            panic!("{o:?}")
        };
        assert!(reason.contains("not received before"), "{reason}");
        let not = |t: &AccountTx| {
            let o = hop_into(t, USER, HOP_DAI, 100);
            let BridgeOutcome::NotRecorded { reason } = o else {
                panic!("{o:?}")
            };
            reason
        };
        // It kept the sender's ether and paid the bridge from what it held, or passed on
        // another amount, or split it, or the record's amount reached the recording contract
        // in two parts from outside.
        for (out, why) in [
            (
                vec![ether(HOP_DAI, other, 100), ether(HOP_DAI, HOP_ETH, 100)],
                "did not pass on",
            ),
            (vec![ether(HOP_DAI, HOP_ETH, 90)], "not one of each"),
            (
                vec![ether(HOP_DAI, HOP_ETH, 60), ether(HOP_DAI, HOP_ETH, 40)],
                "not one of each",
            ),
            (
                vec![
                    ether(HOP_DAI, other, 100),
                    ether(other, HOP_ETH, 60),
                    ether(other, HOP_ETH, 40),
                ],
                "not one of each",
            ),
        ] {
            let mut t = tx(vec![hop_record(100, 0)]);
            t.transfers = [vec![ether(USER, HOP_DAI, 100)], out].concat();
            let reason = not(&t);
            assert!(reason.contains(why), "{reason}: {:?}", t.transfers);
        }
        // A contract that made a record of the asset sent some of it on to another of the
        // bridge's contracts.
        let mut t = tx(vec![hop_record(100, 0)]);
        t.transfers = vec![ether(USER, HOP_DAI, 100), ether(HOP_DAI, HOP_ETH, 100)];
        t.bridge_deposits.as_mut().unwrap()[0].contract = eth(HOP_DAI);
        assert!(not(&t).contains("which made a record"), "{}", not(&t));
    }

    #[test]
    fn a_recording_contract_must_receive_its_records_amounts() {
        // Two records of 100 by the ether bridge, two transfers of 100 into the entity from
        // outside, but only one reached the recording contract: the other went into a
        // recording contract of another asset (the DAI bridge, which recorded DAI).
        let other = "0x00000000000000000000000000000000000000aa";
        let mut dai = hop_to(7, other, 100);
        dai.contract = eth(HOP_DAI);
        dai.token = Some(eth(PENDLE));
        let mut t = tx(vec![hop_to(100, USER, 10), hop_to(100, USER, 10), dai]);
        let mut pendle_in = ether(other, HOP_DAI, 7);
        pendle_in.asset = pendle();
        t.transfers = vec![
            ether(USER, HOP_ETH, 100),
            ether(other, HOP_DAI, 100),
            pendle_in,
        ];
        let o = hop_outcome(&t, USER, 100);
        let BridgeOutcome::NotRecorded { reason } = &o else {
            panic!("{o:?}")
        };
        assert!(
            reason.contains("made 2 record(s)") && reason.contains("received 1"),
            "{reason}"
        );
    }

    // Synapse's bridge and zap (one entity), as the `synapse-bridge` pack labels them, and
    // WETH9.
    const SYN_BRIDGE: &str = "0x2796317b0ff8538f253012862c06787adfb8ceb6";
    const SYN_ZAP: &str = "0x6571d6be3d8460cf5f7d6711cd9961860029d85f";
    const WETH: &str = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";

    fn synapse_labels() -> MemoryLabels {
        MemoryLabels::new([
            label(SYN_BRIDGE, "Synapse (bridge)"),
            label(SYN_ZAP, "Synapse (bridge)"),
        ])
    }

    /// Synapse's record of `amount` of WETH for the user on chain 42161.
    fn synapse_weth(amount: u128) -> BridgeDeposit {
        BridgeDeposit {
            index: 177,
            protocol: BridgeProtocol::Synapse,
            contract: eth(SYN_BRIDGE),
            relay: None,
            depositor: None,
            recipient: USER.into(),
            token: Some(eth(WETH)),
            remote_token: None,
            amount,
            fee: Default::default(),
            arrival: None,
            to_chain: Some(ct_core::ToChain {
                id: 42161,
                contract: None,
                numbering: Default::default(),
            }),
            withdrawal: None,
            swap: None,
            wormhole: None,
        }
    }

    /// `amount` of WETH moved from `from` to `to`, at log `index`.
    fn weth(from: &str, to: &str, amount: u128, index: u32) -> ct_core::Transfer {
        let mut t = ether(from, to, amount);
        t.asset = Asset::token(Chain::Ethereum, eth(WETH), "WETH", 18);
        t.kind = ct_core::TransferKind::Token;
        t.index = index;
        t
    }

    /// The zap's `depositETH`: the user's ether into the zap, the zap's into WETH9, WETH9's
    /// `Deposit` crediting the zap, the record, and the bridge's pull of WETH from the zap.
    fn zap_deposit(amount: u128) -> AccountTx {
        let mut t = tx(vec![synapse_weth(amount)]);
        t.transfers = vec![
            ether(USER, SYN_ZAP, amount),
            ether(SYN_ZAP, WETH, amount),
            weth(WETH, SYN_ZAP, amount, 176),
            weth(SYN_ZAP, SYN_BRIDGE, amount, 178),
        ];
        t
    }

    fn zap_outcome(t: &AccountTx, amount: u128) -> BridgeOutcome {
        let native = Asset::native(Chain::Ethereum);
        match_deposit(
            t,
            &eth(USER),
            &eth(SYN_ZAP),
            &native,
            amount,
            &synapse_labels(),
        )
    }

    fn zap_refused(t: &AccountTx) -> String {
        let o = zap_outcome(t, 100);
        let BridgeOutcome::NotRecorded { reason } = o else {
            panic!("{o:?}")
        };
        reason
    }

    #[test]
    fn ether_a_bridge_wrapped_is_paired_with_its_record_of_weth() {
        let t = zap_deposit(100);
        let o = zap_outcome(&t, 100);
        let BridgeOutcome::Recorded { deposit, wrap, .. } = &o else {
            panic!("{o:?}")
        };
        assert_eq!(**deposit, synapse_weth(100));
        assert_eq!(
            wrap.as_deref(),
            Some(&Wrap {
                weth: eth(WETH),
                index: 176,
                credited: eth(SYN_ZAP),
                others: 0,
                returned: None,
                message_fee: None,
            })
        );
        // Another amount is not this record's.
        assert!(matches!(
            zap_outcome(&t, 99),
            BridgeOutcome::NotRecorded { .. }
        ));
        // WETH sent in directly is paired without a wrap.
        let mut t = tx(vec![synapse_weth(100)]);
        t.transfers = vec![
            weth(USER, SYN_ZAP, 100, 10),
            weth(SYN_ZAP, SYN_BRIDGE, 100, 12),
        ];
        let o = match_deposit(
            &t,
            &eth(USER),
            &eth(SYN_ZAP),
            &Asset::token(Chain::Ethereum, eth(WETH), "WETH", 18),
            100,
            &synapse_labels(),
        );
        assert!(
            matches!(o, BridgeOutcome::Recorded { wrap: None, .. }),
            "{o:?}"
        );
    }

    #[test]
    fn ether_is_paired_with_weth_only_when_every_step_is_seen() {
        let other = "0x00000000000000000000000000000000000000aa";
        // Ether moved by contracts not listed.
        let mut t = zap_deposit(100);
        t.internal_unlisted = true;
        assert!(zap_refused(&t).contains("not known"));
        // No wrap: the zap paid the bridge WETH it held.
        let mut t = zap_deposit(100);
        t.transfers.remove(2);
        assert!(zap_refused(&t).contains("0 wrap(s)"));
        // Two ether transfers of the amount in, one wrap.
        let mut t = zap_deposit(100);
        t.transfers.push(ether(other, SYN_ZAP, 100));
        assert!(zap_refused(&t).contains("1 wrap(s)"));
        // The wrap's ether not paid by the contract it credited.
        let mut t = zap_deposit(100);
        t.transfers[1] = ether(other, WETH, 100);
        let reason = zap_refused(&t);
        assert!(reason.contains("paid the WETH contract 0"), "{reason}");
        // The zap kept the sender's ether (and paid WETH9 from what it held).
        let mut t = zap_deposit(100);
        t.transfers.push(ether(SYN_ZAP, other, 100));
        assert!(zap_refused(&t).contains("did not pass on"));
        // A transfer of WETH of the amount into the bridge from outside besides the wrap.
        let mut t = zap_deposit(100);
        t.transfers.push(weth(other, SYN_BRIDGE, 100, 190));
        let reason = zap_refused(&t);
        assert!(
            reason.contains("1 deposit(s)") && reason.contains("2 transfer(s)"),
            "{reason}"
        );
        // The sender's transfer is not among the ether into the bridge.
        let mut t = zap_deposit(100);
        t.transfers[0] = ether(other, SYN_ZAP, 100);
        assert!(zap_refused(&t).contains("not among"));
        // A record of WETH that names a depositor is not paired with ether.
        let mut t = zap_deposit(100);
        t.bridge_deposits.as_mut().unwrap()[0].depositor = Some(eth(USER));
        assert!(matches!(
            zap_outcome(&t, 100),
            BridgeOutcome::NotRecorded { .. }
        ));
    }

    #[test]
    fn a_contract_that_records_does_not_wrap_ether_it_held() {
        // The bridge wraps ether it held before the transaction and records WETH, while the
        // zap sends the sender's ether elsewhere: the counts agree (one ether transfer in, one
        // wrap), but the bridge made no record of ether, so it is held to pass on what it
        // took of ether, and it took none.
        let other = "0x00000000000000000000000000000000000000aa";
        let mut t = tx(vec![synapse_weth(100)]);
        t.transfers = vec![
            ether(USER, SYN_ZAP, 100),
            ether(SYN_ZAP, other, 100),
            ether(SYN_BRIDGE, WETH, 100),
            weth(WETH, SYN_BRIDGE, 100, 176),
        ];
        let reason = zap_refused(&t);
        assert!(
            reason.contains(SYN_BRIDGE) && reason.contains("did not pass on"),
            "{reason}"
        );
    }

    #[test]
    fn a_contract_that_records_ether_does_not_wrap_the_traced_ether() {
        // The bridge records ether of another amount as well as WETH, and is credited the wrap
        // it paid for; the zap sent the traced ether elsewhere, so the wrap was paid from a
        // balance the bridge held. As a recording contract of ether the bridge is not held to
        // pass ether on, so a contract credited a wrap may make no record of ether.
        let (other, third) = (
            "0x00000000000000000000000000000000000000aa",
            "0x00000000000000000000000000000000000000bb",
        );
        let mut of_ether = synapse_weth(7);
        (of_ether.index, of_ether.token) = (175, None);
        let mut t = tx(vec![synapse_weth(100), of_ether]);
        t.transfers = vec![
            ether(USER, SYN_ZAP, 100),
            ether(SYN_ZAP, other, 100),
            ether(third, SYN_BRIDGE, 7),
            ether(SYN_BRIDGE, WETH, 100),
            weth(WETH, SYN_BRIDGE, 100, 176),
        ];
        let reason = zap_refused(&t);
        assert!(
            reason.contains(SYN_BRIDGE) && reason.contains("also recorded"),
            "{reason}"
        );
        // Into the bridge itself, its records of ether account for what it received.
        t.transfers[0] = ether(USER, SYN_BRIDGE, 100);
        t.transfers[1] = ether(SYN_BRIDGE, other, 100);
        let native = Asset::native(Chain::Ethereum);
        let o = match_deposit(
            &t,
            &eth(USER),
            &eth(SYN_BRIDGE),
            &native,
            100,
            &synapse_labels(),
        );
        let BridgeOutcome::NotRecorded { reason } = o else {
            panic!("{o:?}")
        };
        assert!(reason.contains(SYN_BRIDGE), "{reason}");
    }

    #[test]
    fn two_wraps_of_one_amount_pair_two_records() {
        let other = "0x00000000000000000000000000000000000000aa";
        let mut t = zap_deposit(100);
        let mut second = synapse_weth(100);
        second.index = 181;
        t.bridge_deposits.as_mut().unwrap().push(second);
        t.transfers.extend([
            ether(other, SYN_ZAP, 100),
            ether(SYN_ZAP, WETH, 100),
            weth(WETH, SYN_ZAP, 100, 180),
            weth(SYN_ZAP, SYN_BRIDGE, 100, 182),
        ]);
        let o = zap_outcome(&t, 100);
        let BridgeOutcome::Recorded {
            identical, wrap, ..
        } = &o
        else {
            panic!("{o:?}")
        };
        assert_eq!((*identical, wrap.as_ref().map(|w| w.others)), (1, Some(1)));
        // Saying different things: which is this ether's is not known.
        t.bridge_deposits.as_mut().unwrap()[1].recipient = other.into();
        assert!(matches!(
            zap_outcome(&t, 100),
            BridgeOutcome::Ambiguous { .. }
        ));
    }

    #[test]
    fn records_of_another_asset_say_so() {
        // Stablecoins turned into Synapse's nUSD before the deposit: the record is of nUSD.
        let mut d = synapse_weth(95);
        d.token = Some(eth(PENDLE));
        let mut t = tx(vec![d]);
        t.transfers = vec![ether(USER, SYN_ZAP, 100)];
        assert!(zap_refused(&t).contains("another asset"));
    }
    // Wormhole's token bridge and core (one entity), as the `wormhole` pack labels them.
    const WH_BRIDGE: &str = "0x3ee18b2214aff97000d974cf647e7c347e8fa585";
    const WH_CORE: &str = "0x98f3c9e6e3face36baad05fe09d375ef1464288b";
    const UNIT: u128 = 10_000_000_000;

    fn wormhole_labels() -> MemoryLabels {
        MemoryLabels::new([label(WH_BRIDGE, "Wormhole"), label(WH_CORE, "Wormhole")])
    }

    /// The token bridge's record of `amount` of `token` (with its `fee`), naming `depositor`
    /// (a `TransferWithPayload`) or none (a `Transfer`); the core's message fee `message_fee`.
    fn wh_record(
        token: &str,
        amount: u128,
        fee: u128,
        depositor: Option<&str>,
        message_fee: Option<u128>,
    ) -> BridgeDeposit {
        BridgeDeposit {
            index: 40,
            protocol: if depositor.is_some() {
                BridgeProtocol::WormholeWithPayload
            } else {
                BridgeProtocol::Wormhole
            },
            contract: eth(WH_BRIDGE),
            relay: Some(eth(WH_CORE)),
            depositor: depositor.map(eth),
            recipient: format!("0x{:0>64}", &USER[2..]),
            token: Some(eth(token)),
            remote_token: None,
            amount,
            fee: ct_core::DepositFee {
                stated: (fee > 0).then_some(fee),
                ..Default::default()
            },
            arrival: None,
            to_chain: Some(ct_core::ToChain {
                id: 23,
                contract: None,
                numbering: ct_core::ChainNumbering::Wormhole,
            }),
            withdrawal: None,
            swap: None,
            wormhole: Some(ct_core::WormholeMessage {
                sequence: 7,
                amount: amount / UNIT,
                fee: fee / UNIT,
                decimals: 18,
                origin: None,
                payload: depositor.map(|_| ct_core::WormholePayload {
                    len: 1,
                    keccak: "0x00".into(),
                }),
                message_fee,
            }),
        }
    }

    fn pendle_moved(from: &str, to: &str, amount: u128, index: u32) -> ct_core::Transfer {
        let mut t = ether(from, to, amount);
        t.asset = pendle();
        t.kind = ct_core::TransferKind::Token;
        t.index = index;
        t
    }

    fn wh_outcome(t: &AccountTx, from: &str, asset: &Asset, amount: u128) -> BridgeOutcome {
        match_deposit(
            t,
            &eth(from),
            &eth(WH_BRIDGE),
            asset,
            amount,
            &wormhole_labels(),
        )
    }

    fn wh_refused(t: &AccountTx, from: &str, asset: &Asset, amount: u128) -> String {
        let o = wh_outcome(t, from, asset, amount);
        let BridgeOutcome::NotRecorded { reason } = o else {
            panic!("{o:?}")
        };
        reason
    }

    #[test]
    fn a_wormhole_transfer_of_a_token_is_paired_by_amount() {
        let k = 5 * UNIT;
        let mut t = tx(vec![wh_record(PENDLE, 4 * UNIT, UNIT, None, Some(0))]);
        t.transfers = vec![pendle_moved(USER, WH_BRIDGE, k, 3)];
        let o = wh_outcome(&t, USER, &pendle(), k);
        assert!(
            matches!(
                o,
                BridgeOutcome::Recorded {
                    identical: 0,
                    wrap: None,
                    ..
                }
            ),
            "{o:?}"
        );
        // A Wormhole-wrapped token: pulled, then burned by the bridge.
        t.transfers.push(pendle_moved(WH_BRIDGE, ZERO, k, 4));
        assert!(matches!(
            wh_outcome(&t, USER, &pendle(), k),
            BridgeOutcome::Recorded { .. }
        ));
        // Another transfer of the amount into the bridge: which paid the record is not shown.
        t.transfers.push(pendle_moved(ZERO_ONE, WH_BRIDGE, k, 5));
        assert!(wh_refused(&t, USER, &pendle(), k).contains("2 transfer(s)"));
    }

    const ZERO: &str = "0x0000000000000000000000000000000000000000";
    const ZERO_ONE: &str = "0x0000000000000000000000000000000000000001";

    #[test]
    fn a_wormhole_record_naming_its_caller_needs_as_many_of_its_transfers() {
        let k = 5 * UNIT;
        let mut t = tx(vec![wh_record(PENDLE, k, 0, Some(USER), Some(0))]);
        t.transfers = vec![pendle_moved(USER, WH_BRIDGE, k, 3)];
        assert!(matches!(
            wh_outcome(&t, USER, &pendle(), k),
            BridgeOutcome::Recorded { .. }
        ));
        // Naming another caller (a router that called the bridge): not this sender's.
        let mut other = t.clone();
        other.bridge_deposits.as_mut().unwrap()[0].depositor = Some(eth(ZERO_ONE));
        assert!(wh_refused(&other, USER, &pendle(), k).contains("none of"));
        // Not by the alias Arbitrum and OP Stack chains give an Ethereum contract.
        let alias = ct_core::l1_to_l2_alias(&eth(USER)).unwrap();
        other.bridge_deposits.as_mut().unwrap()[0].depositor = Some(eth(&alias));
        assert!(wh_refused(&other, USER, &pendle(), k).contains("none of"));
        // Two transfers of the amount by the sender, one record naming it.
        t.transfers.push(pendle_moved(USER, WH_BRIDGE, k, 6));
        let reason = wh_refused(&t, USER, &pendle(), k);
        assert!(
            reason.contains("1 deposit(s)") && reason.contains("2 transfer(s)"),
            "{reason}"
        );
        // A record naming the sender and one naming none, of one amount: not decided.
        let mut t = tx(vec![
            wh_record(PENDLE, k, 0, Some(USER), Some(0)),
            wh_record(PENDLE, k, 0, None, Some(0)),
        ]);
        t.transfers = vec![
            pendle_moved(USER, WH_BRIDGE, k, 3),
            pendle_moved(ZERO_ONE, WH_BRIDGE, k, 6),
        ];
        assert!(wh_refused(&t, USER, &pendle(), k).contains("others that do not"));
    }

    /// `wrapAndTransferETH` paid `k` wei by `from`, with the core's fee `f`: the call's ether
    /// in, the part below Wormhole's units back, the rest into WETH9, the fee to the core,
    /// WETH9's `Deposit` crediting the bridge at log `log`, and the record (`fee` of it the
    /// relayer's).
    fn wh_ether(from: &str, k: u128, f: u128, fee: u128, log: u32) -> AccountTx {
        let r = (k - f) % UNIT;
        let w = k - f - r;
        let mut t = tx(vec![wh_record(WETH, w - fee, fee, None, Some(f))]);
        t.transfers = vec![ether(from, WH_BRIDGE, k)];
        if r > 0 {
            t.transfers.push(ether(WH_BRIDGE, from, r));
        }
        t.transfers.push(ether(WH_BRIDGE, WETH, w));
        if f > 0 {
            t.transfers.push(ether(WH_BRIDGE, WH_CORE, f));
        }
        t.transfers.push(weth(WETH, WH_BRIDGE, w, log));
        t
    }

    fn native() -> Asset {
        Asset::native(Chain::Ethereum)
    }

    #[test]
    fn ether_wormhole_wrapped_is_paired_by_its_split() {
        let k = 3 * UNIT + 7;
        let t = wh_ether(USER, k, 0, UNIT, 41);
        let o = wh_outcome(&t, USER, &native(), k);
        let BridgeOutcome::Recorded { deposit, wrap, .. } = &o else {
            panic!("{o:?}")
        };
        assert_eq!(deposit.amount, 2 * UNIT);
        assert_eq!(
            wrap.as_deref(),
            Some(&Wrap {
                weth: eth(WETH),
                index: 41,
                credited: eth(WH_BRIDGE),
                others: 0,
                returned: Some(7),
                message_fee: None,
            })
        );
        // Whatever the order the moves are listed in.
        let mut shuffled = t.clone();
        shuffled.transfers.reverse();
        assert_eq!(wh_outcome(&shuffled, USER, &native(), k), o);
        // No part to send back, and a message fee paid on to the core.
        let f = 1000;
        let t = wh_ether(USER, 3 * UNIT + f, f, 0, 41);
        let o = wh_outcome(&t, USER, &native(), 3 * UNIT + f);
        let BridgeOutcome::Recorded { wrap: Some(w), .. } = &o else {
            panic!("{o:?}")
        };
        assert_eq!((w.returned, w.message_fee), (None, Some(f)));
    }

    #[test]
    fn ether_wormhole_did_not_split_as_its_code_does_is_not_paired() {
        let k = 3 * UNIT + 7;
        let refused = |t: &AccountTx| wh_refused(t, USER, &native(), k);
        // The part below its units not sent back, or sent to another.
        let mut t = wh_ether(USER, k, 0, 0, 41);
        t.transfers.remove(1);
        assert!(refused(&t).contains("not those its code makes"));
        t.transfers.push(ether(WH_BRIDGE, ZERO_ONE, 7));
        assert!(refused(&t).contains("not those its code makes"));
        // Ether sent to the bridge that it did not wrap (its `receive`).
        let mut t = wh_ether(USER, k, 0, 0, 41);
        t.transfers.push(ether(ZERO_ONE, WH_BRIDGE, 5 * UNIT));
        assert!(refused(&t).contains("not those its code makes"));
        // WETH did not credit the bridge the wrap.
        let mut t = wh_ether(USER, k, 0, 0, 41);
        t.transfers.pop();
        assert!(refused(&t).contains("credited 0 wrap(s)"));
        // The core's fee not read the same before and after the block.
        let mut t = wh_ether(USER, k, 0, 0, 41);
        t.bridge_deposits.as_mut().unwrap()[0]
            .wormhole
            .as_mut()
            .unwrap()
            .message_fee = None;
        assert!(refused(&t).contains("message fee"));
        // Ether moved by contracts not listed.
        let mut t = wh_ether(USER, k, 0, 0, 41);
        t.internal_unlisted = true;
        assert!(refused(&t).contains("not known"));
        // A record of another amount of WETH.
        let mut t = wh_ether(USER, k, 0, 0, 41);
        t.bridge_deposits.as_mut().unwrap()[0].amount = UNIT;
        assert!(refused(&t).contains("none of its records"));
    }

    #[test]
    fn ether_wormhole_transfer_not_in_the_transaction_is_not_paired() {
        // Another payer's wrap and record: a transfer of the sender's that the transaction read
        // does not hold is paired with nothing, whatever its amount (none panics).
        let t = wh_ether(ZERO_ONE, UNIT, 0, 0, 41);
        for k in [UNIT, 5, 2 * UNIT + 3] {
            assert!(
                wh_refused(&t, USER, &native(), k).contains("not among"),
                "{k}"
            );
        }
        let t = wh_ether(ZERO_ONE, UNIT + 1000, 1000, 0, 41);
        for k in [1000, UNIT, 5] {
            assert!(
                wh_refused(&t, USER, &native(), k).contains("not among"),
                "{k}"
            );
        }
    }

    #[test]
    fn ether_of_the_message_fee_alone_is_not_a_deposit() {
        let f = 1000;
        let k = 5 * UNIT;
        let mut t = tx(vec![wh_record(PENDLE, k, 0, None, Some(f))]);
        t.transfers = vec![
            ether(USER, WH_BRIDGE, f),
            ether(WH_BRIDGE, WH_CORE, f),
            pendle_moved(USER, WH_BRIDGE, k, 3),
        ];
        assert!(wh_refused(&t, USER, &native(), f).contains("is the message fee"));
        // And the token is paired as ever.
        assert!(matches!(
            wh_outcome(&t, USER, &pendle(), k),
            BridgeOutcome::Recorded { .. }
        ));
    }

    #[test]
    fn ether_wormhole_wrapped_for_a_named_caller() {
        let k = 3 * UNIT + 7;
        let mut t = wh_ether(USER, k, 0, 0, 41);
        let d = &mut t.bridge_deposits.as_mut().unwrap()[0];
        d.depositor = Some(eth(USER));
        d.protocol = BridgeProtocol::WormholeWithPayload;
        assert!(matches!(
            wh_outcome(&t, USER, &native(), k),
            BridgeOutcome::Recorded { .. }
        ));
        t.bridge_deposits.as_mut().unwrap()[0].depositor = Some(eth(ZERO_ONE));
        assert!(wh_refused(&t, USER, &native(), k).contains("naming this sender"));
    }

    #[test]
    fn identical_wormhole_records_differ_only_in_sequence() {
        let k = 3 * UNIT;
        let mut t = wh_ether(USER, k, 0, 0, 41);
        let second = wh_ether(ZERO_ONE, k, 0, 0, 45);
        let mut d = second.bridge_deposits.clone().unwrap().remove(0);
        d.index = 46;
        d.wormhole.as_mut().unwrap().sequence = 8;
        t.bridge_deposits.as_mut().unwrap().push(d);
        t.transfers.extend(second.transfers);
        let o = wh_outcome(&t, USER, &native(), k);
        let BridgeOutcome::Recorded {
            identical, wrap, ..
        } = &o
        else {
            panic!("{o:?}")
        };
        assert_eq!((*identical, wrap.as_ref().map(|w| w.others)), (1, Some(1)));
    }
}
