//! `chaintrail eth trace` / `chaintrail tron trace`: account-chain traces (ADR-0012).

use std::fmt::Write as _;
use std::io::{IsTerminal, Write as _};

use anyhow::{Result, bail};
use ct_core::time::format_utc;
use ct_core::{Address, Amount, ArrivalOutcome, Asset, Chain, Claim};
use ct_providers::AccountProvider;
use ct_trace::account::testing::AccountRecorder;
use ct_trace::account::{
    AccountLead, AccountSeed, AccountTraceConfig, AccountTraceReport, AllocationRule, BridgeExit,
    BridgeOutcome, trace_account,
};
use ct_trace::{Direction, LeadKind};

pub struct AccountTraceArgs {
    pub chain: Chain,
    pub hash: String,
    pub to: String,
    pub token: Option<String>,
    pub backward: bool,
    pub max_hops: u32,
    pub max_addresses: u32,
    pub max_history: u32,
    /// Minimum branch in units of the seed asset ("0.5").
    pub min: Option<String>,
    pub rule: String,
    pub no_address_checks: bool,
    /// Save every fetched response here, for offline replay (golden tests, bug reports).
    pub record: Option<std::path::PathBuf>,
    /// Trace as the chain stood at this block (later movements ignored).
    pub as_of: Option<u64>,
    /// Then check every fact the trace read against second sources (ADR-0015).
    pub verify: bool,
}

pub fn parse_rule(s: &str) -> Result<AllocationRule> {
    Ok(match s.to_ascii_lowercase().replace('_', "-").as_str() {
        "pro-rata" | "prorata" | "haircut" => AllocationRule::ProRata,
        "fifo" => AllocationRule::Fifo,
        "lifo" => AllocationRule::Lifo,
        "libr" => AllocationRule::Libr,
        "poison" => AllocationRule::Poison,
        other => bail!("unknown allocation rule {other}: use pro-rata, fifo, lifo, libr or poison"),
    })
}

/// A decimal amount ("12.5") in base units with `decimals`, exactly (no floating point).
pub fn parse_units(s: &str, decimals: u8) -> Result<u128> {
    let t = decimal_point(s, decimals)?;
    let (int, frac) = t.split_once('.').unwrap_or((&t, ""));
    if int.is_empty() && frac.is_empty()
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        bail!("not an amount: {s}");
    }
    if frac.len() > decimals as usize {
        bail!("{s} has more than {decimals} decimals");
    }
    let digits = format!("{int}{frac:0<width$}", width = decimals as usize);
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Ok(0);
    }
    digits
        .parse::<u128>()
        .map_err(|_| anyhow::anyhow!("amount too large: {s}"))
}

/// The amount with a point for decimals and no separators, read as the app's forms read it
/// (`app/ui/src/lib/format.ts`, `parseUnits`): commas are thousands separators in groups of
/// three ("1,000", "12,345.5"), or a decimal comma when there is no point and at most
/// `decimals` digits follow ("0,5"). Anything else with a comma is ambiguous and refused.
pub fn decimal_point(s: &str, decimals: u8) -> Result<String> {
    let t: String = s.trim().chars().filter(|c| !c.is_whitespace()).collect();
    if !t.contains(',') {
        return Ok(t);
    }
    let (int, rest) = match t.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (t.as_str(), None),
    };
    let groups: Vec<&str> = int.split(',').collect();
    let thousands = groups.len() > 1
        && groups[0].len() <= 3
        && groups[0].starts_with(|c: char| ('1'..='9').contains(&c))
        && groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_digit()))
        && groups[1..].iter().all(|g| g.len() == 3);
    if thousands {
        return Ok(match rest {
            Some(f) => format!("{}.{f}", groups.concat()),
            None => groups.concat(),
        });
    }
    if rest.is_none()
        && decimals > 0
        && groups.len() == 2
        && !groups[0].is_empty()
        && (1..=decimals as usize).contains(&groups[1].len())
        && groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_digit()))
    {
        return Ok(format!("{}.{}", groups[0], groups[1]));
    }
    bail!("{s}: write the amount with a point for decimals (e.g. 1000 or 1.5)")
}

fn units(a: &Asset, v: u128) -> String {
    format!(
        "{} {}",
        Amount::new(v, a.decimals).to_decimal_string(),
        a.symbol
    )
}

fn share(part: u128, whole: u128) -> String {
    if whole == 0 {
        return "-".into();
    }
    let bps = ct_trace::account::allocate::mul_div(part, 10_000, whole);
    format!("{}.{:02}%", bps / 100, bps % 100)
}

pub async fn account_trace(
    p: &dyn AccountProvider,
    labels: &dyn ct_core::LabelLookup,
    args: AccountTraceArgs,
    json: bool,
) -> Result<String> {
    let chain = args.chain;
    let token = args
        .token
        .as_deref()
        .map(|t| Address::parse(chain, t))
        .transpose()?;
    let seed = AccountSeed {
        tx_hash: ct_providers::account::normalize_tx_hash(chain, &args.hash)?,
        to: Address::parse(chain, &args.to)?,
        token,
    };
    // The minimum is given in the seed asset's units: its decimals come from the seed
    // transaction.
    let min_amount = match &args.min {
        None => None,
        Some(m) => {
            let tx = p.tx(&seed.tx_hash).await?;
            let decimals = tx
                .transfers
                .iter()
                .find(|t| t.to == seed.to && t.asset.contract == seed.token)
                .map(|t| t.asset.decimals)
                .unwrap_or(chain.native_decimals());
            Some(parse_units(m, decimals)?)
        }
    };
    let config = AccountTraceConfig {
        direction: if args.backward {
            Direction::Backward
        } else {
            Direction::Forward
        },
        max_hops: args.max_hops,
        max_addresses: args.max_addresses,
        max_history: args.max_history,
        min_amount,
        rule: parse_rule(&args.rule)?,
        check_addresses: !args.no_address_checks,
        as_of_height: args.as_of,
        ..Default::default()
    };
    let show_progress = std::io::stderr().is_terminal();
    let mut progress = |pr: ct_trace::Progress| {
        if show_progress {
            let mut e = std::io::stderr().lock();
            let _ = write!(
                e,
                "\r  read {} address histories · {} addresses queued · {} leads   ",
                pr.txs_examined, pr.pending, pr.leads
            );
            let _ = e.flush();
        }
    };
    let history_source = p.history_source();
    let tx_source = p.name().to_string();
    let (mut report, recording) = if args.record.is_some() || args.verify {
        let recorder = AccountRecorder::new(p);
        let recorded_labels = recorder.labels(labels);
        let r = trace_account(&recorder, &recorded_labels, seed, config, &mut progress).await?;
        (r, Some(recorder.into_recording()))
    } else {
        (
            trace_account(p, labels, seed, config, &mut progress).await?,
            None,
        )
    };
    if show_progress {
        eprint!("\r{:70}\r", "");
    }
    // Each deposit a bridge recorded, looked up on the rollup it went to (ADR-0026), and each
    // withdrawal from a rollup on Ethereum (ADR-0027), read live with the same Alchemy key.
    let reach = ct_trace::account::arrival_chains(chain);
    let arrivals = match crate::verify_cmd::alchemy_key() {
        Some(key) if !reach.is_empty() => {
            let http = ct_providers::default_http_client()?;
            let key: ct_providers::KeySource = std::sync::Arc::new(move || Some(key.clone()));
            let readers = reach
                .iter()
                .filter_map(|c| ct_providers::evm_provider(*c, http.clone(), key.clone()))
                .collect();
            let reader = ct_trace::account::BridgeArrivals::new(readers);
            ct_trace::account::read_arrivals(&mut report, &reader).await
        }
        _ => Vec::new(),
    };
    // The tip the trace ended at: histories read to their end hold everything up to it.
    let recording = match recording {
        Some(mut rec) => {
            rec.tip_height = match args.as_of {
                Some(h) => Some(h),
                None => p.tip_height().await.ok(),
            };
            rec.history_source = Some(history_source);
            rec.tx_source = Some(tx_source);
            rec.arrivals = arrivals;
            Some(rec)
        }
        None => None,
    };
    if let (Some(path), Some(rec)) = (&args.record, &recording) {
        std::fs::write(path, serde_json::to_string(rec)?)?;
    }
    let verification = match (&recording, args.verify) {
        (Some(rec), true) => Some(crate::verify_cmd::verify_account(args.chain, rec).await?),
        _ => None,
    };
    if json {
        return Ok(match verification {
            Some(v) => serde_json::to_string_pretty(&serde_json::json!({
                "report": report,
                "verification": v,
            }))?,
            None => serde_json::to_string_pretty(&report)?,
        });
    }
    let mut text = render(&report, p.name())?;
    if let Some(v) = &verification {
        text.push('\n');
        text.push_str(&crate::verify_cmd::render(v)?);
    }
    Ok(text)
}

fn render_lead(out: &mut String, n: usize, l: &AccountLead, r: &AccountTraceReport) -> Result<()> {
    writeln!(
        out,
        "{n:>3}. {:>24} {:>8}  {}",
        units(&l.asset, l.amount),
        share(l.seed_equivalent, r.seed_amount),
        l.title
    )?;
    let kind = match &l.kind {
        LeadKind::Endpoint => "endpoint",
        LeadKind::AtRest => "at rest",
        LeadKind::Mined => "origin",
        LeadKind::Burned => "burned",
        LeadKind::Unexplored { .. } => "not followed",
    };
    let basis = match &l.claim {
        Claim::Fact => "on-chain fact".to_string(),
        Claim::Inference { heuristic, .. } => format!("inferred ({heuristic})"),
        Claim::Attribution { source, .. } => format!("label from {source}"),
    };
    writeln!(
        out,
        "      {kind} · {} confidence · {basis} · {} hop(s){}",
        l.confidence,
        l.hops,
        l.first_time
            .map(|t| format!(" · {}", format_utc(t)))
            .unwrap_or_default()
    )?;
    if let Some(a) = &l.address {
        writeln!(out, "      address {a}")?;
    }
    if let Some(t) = &l.tx_hash {
        writeln!(out, "      tx      {t}")?;
    }
    if l.asset != r.seed_asset {
        writeln!(
            out,
            "      swapped stands for {} of the traced {}",
            units(&r.seed_asset, l.seed_equivalent),
            r.seed_asset.symbol
        )?;
    }
    match &l.claim {
        Claim::Inference { evidence, .. } => {
            for e in evidence {
                writeln!(out, "      why     {e}")?;
            }
        }
        Claim::Attribution { url: Some(u), .. } => writeln!(out, "      source  {u}")?,
        _ => {}
    }
    // The amount's own basis, apart from the identification's (every lead kind).
    let said = matches!(&l.claim, Claim::Inference { heuristic, .. } if heuristic.starts_with("allocation."));
    if let Some(m) = &l.mixed_in {
        if l.certain >= l.amount && l.amount > 0 {
            writeln!(
                out,
                "      amount  on-chain fact whatever the rule: the other funds mixed in ({m}) were too small to replace any of it"
            )?;
        } else if l.certain > 0 {
            writeln!(
                out,
                "      amount  an allocation under the {} rule (funds mixed or swapped in {m}); at least {} of it is traced funds whatever the rule",
                r.allocation,
                units(&l.asset, l.certain)
            )?;
        } else if !said {
            writeln!(
                out,
                "      amount  an allocation under the {} rule: the funds were mixed with others (or swapped) in {m}",
                r.allocation
            )?;
        }
    }
    for x in &l.bridge_exits {
        render_bridge_exit(out, x)?;
    }
    Ok(())
}

/// What the bridge recorded for a transfer into it (ADR-0025).
/// What a Wormhole record states in Wormhole's own terms and how it was paired (ADR-0033).
fn wormhole_lines(
    out: &mut String,
    x: &BridgeExit,
    deposit: &ct_core::BridgeDeposit,
    wrap: Option<&ct_trace::account::Wrap>,
    identical: u32,
    destination: &str,
) -> Result<()> {
    let Some(w) = &deposit.wormhole else {
        return Ok(());
    };
    let word = deposit.recipient.trim_start_matches("0x");
    if word.len() == 64 && word.starts_with(&"0".repeat(24)) {
        writeln!(
            out,
            "              the recipient is the record's 32-byte word; if that chain is an EVM chain, the address 0x{}",
            &word[24..]
        )?;
    }
    let fee = if w.fee > 0 {
        format!(", fee {}", w.fee)
    } else {
        String::new()
    };
    let scale = if w.decimals > 8 {
        format!(
            "the token's base units cut to 8 decimals, times 10^{} for its {} decimals",
            w.decimals - 8,
            w.decimals
        )
    } else {
        format!(
            "the token's own base units, its {} decimals being at most 8",
            w.decimals
        )
    };
    writeln!(
        out,
        "              in Wormhole's units {}{fee} ({scale}; its decimals() before and after the block, on-chain fact)",
        w.amount
    )?;
    if let Some(o) = &w.origin {
        let home = ct_core::WORMHOLE_CHAINS
            .iter()
            .find(|(i, _)| *i == u64::from(o.chain))
            .map(|(_, n)| format!(" ({n} per Wormhole's SDK, an attribution)"))
            .unwrap_or_default();
        writeln!(
            out,
            "              the token is Wormhole's wrapped version of the token {} of Wormhole chain {}{home}, as the record names it, which the token bridge burned (on-chain facts)",
            o.address, o.chain
        )?;
    }
    let sym = &x.asset.symbol;
    let n = identical + 1;
    match &deposit.depositor {
        Some(d) => writeln!(
            out,
            "              the record names the token bridge's caller, {d}; it paid the token bridge as many such amounts in the transaction as records name it, and {destination}'s contracts passed on what they took (on-chain facts)"
        )?,
        None => {
            let paired = match (wrap, identical) {
                (Some(_), 0) => {
                    "it wrapped the amount once and this is its only record of it".to_string()
                }
                (Some(_), _) => format!(
                    "it recorded {n} identical deposits of the amount it wrapped, as many as the transaction's transfers of that amount of WETH into {destination} from outside it (its wraps among them), so each of those transfers paid one of them"
                ),
                (None, 0) => format!(
                    "it is this transfer's as the transaction's only transfer of this amount of {sym} into {destination} from outside it and {destination}'s only record of that amount"
                ),
                (None, _) => format!(
                    "the transaction made {n} transfers of this amount of {sym} into {destination} from outside it and {destination} recorded {n} identical deposits of it, so each of those transfers paid one of them"
                ),
            };
            writeln!(
                out,
                "              the record does not name the depositor: {paired}; {destination}'s contracts passed on what they took (on-chain facts; the token bridge takes each record's amount from its caller in one transfer, or, for a record of WETH, wraps it from the ether of one call, per its code)"
            )?
        }
    }
    if let Some(wr) = wrap {
        let back = wr
            .returned
            .map(|r| {
                format!(
                    ", sent {} back to the sender (the part below Wormhole's units of 10^10 wei)",
                    units(&x.asset, r)
                )
            })
            .unwrap_or_default();
        let fee = wr
            .message_fee
            .map(|f| {
                format!(
                    ", passed the core contract's message fee of {} (read from it at the block) on to it",
                    units(&x.asset, f)
                )
            })
            .unwrap_or_default();
        let one_of = if wr.others > 0 {
            format!(
                "; one of {} wraps of this amount in the transaction: which one wrapped this transfer's ether is not known",
                wr.others + 1
            )
        } else {
            String::new()
        };
        let or_fee = if wr.message_fee.is_some() {
            " or the message fee alone, passed on to the core"
        } else {
            ""
        };
        let what = if back.is_empty() && fee.is_empty() {
            "it"
        } else {
            "the rest"
        };
        writeln!(
            out,
            "              the record is of WETH: the token bridge {} took this ether{back}{fee} and wrapped {what}, as its code does with ether paid into it, and every move of ether into or out of it in the transaction is such a split{or_fee} (on-chain facts: WETH's Deposit event, log {}, contract {}; the moves of ether as the source lists them){one_of}",
            wr.credited, wr.index, wr.weth
        )?;
    }
    if let Some(p) = &w.payload {
        writeln!(
            out,
            "              the record carries {} bytes for the recipient contract (keccak256 {}); that contract's code decides what they mean",
            p.len, p.keccak
        )?;
    }
    Ok(())
}

fn render_bridge_exit(out: &mut String, x: &BridgeExit) -> Result<()> {
    let part = if x.amount < x.transfer_amount {
        format!(
            "{} of {} traced",
            units(&x.asset, x.amount),
            units(&x.asset, x.transfer_amount)
        )
    } else {
        units(&x.asset, x.amount)
    };
    writeln!(
        out,
        "      bridge  {part} sent by {} in {}",
        x.from, x.tx_hash
    )?;
    match &x.outcome {
        BridgeOutcome::Recorded {
            destination,
            destination_claim,
            deposit,
            identical,
            wrap,
        } => {
            let source = match destination_claim {
                Claim::Attribution { source, .. } => format!("label from {source}"),
                _ => "label".into(),
            };
            let wormhole = matches!(
                deposit.protocol,
                ct_core::BridgeProtocol::Wormhole | ct_core::BridgeProtocol::WormholeWithPayload
            );
            match &deposit.withdrawal {
                None if wormhole => writeln!(
                    out,
                    "              deposit recorded on Ethereum for recipient {} (on-chain fact: the {} message of the token bridge {}, published by Wormhole's core contract {}: LogMessagePublished, log {}, sequence {}; Wormhole names a message by its chain, 2, its emitter, the token bridge, and its sequence, per its whitepaper)",
                    deposit.recipient,
                    deposit.protocol.as_str(),
                    deposit.contract,
                    deposit
                        .relay
                        .as_ref()
                        .map(|r| r.as_str())
                        .unwrap_or_default(),
                    deposit.index,
                    deposit
                        .wormhole
                        .as_ref()
                        .map(|w| w.sequence)
                        .unwrap_or_default()
                )?,
                None => writeln!(
                    out,
                    "              deposit recorded on Ethereum for recipient {} (on-chain fact: {} event, log {}, contract {})",
                    deposit.recipient,
                    deposit.protocol.as_str(),
                    deposit.index,
                    deposit.contract
                )?,
                Some(w) => writeln!(
                    out,
                    "              withdrawal to {} recorded on {} for recipient {} (on-chain fact: {} event, log {}, contract {}; known there to {} as {})",
                    w.chain.display_name(),
                    deposit.contract.chain().display_name(),
                    deposit.recipient,
                    deposit.protocol.as_str(),
                    deposit.index,
                    deposit.contract,
                    w.contract,
                    w.id
                )?,
            }
            let way = if deposit.withdrawal.is_some() {
                "through"
            } else {
                "to"
            };
            writeln!(
                out,
                "              {way} {destination} ({source}, {} confidence)",
                destination_claim.confidence()
            )?;
            if wormhole {
                wormhole_lines(out, x, deposit, wrap.as_deref(), *identical, destination)?;
            } else if deposit.depositor.is_none() {
                // ADR-0031, ADR-0032: paired by amount, the rule for records without a
                // depositor; ether through the bridge's wrap into WETH.
                let sym = &x.asset.symbol;
                let n = identical + 1;
                let paired = match (wrap, *identical) {
                    (None, 0) => format!(
                        "it is this transfer's as the transaction's only transfer of this amount of {sym} into {destination} from outside it and {destination}'s only record of that amount"
                    ),
                    (None, _) => format!(
                        "the transaction made {n} transfers of this amount of {sym} into {destination} from outside it and {destination} recorded {n} identical deposits of it, so each of those transfers paid one of them"
                    ),
                    (Some(_), 0) => format!(
                        "it is this transfer's as the transaction's only transfer of this amount of {sym} into {destination} from outside it, wrapped in the only wrap of that amount crediting {destination}, and {destination}'s only record of that amount of WETH"
                    ),
                    (Some(w), _) => format!(
                        "the transaction made {} transfers of this amount of {sym} into {destination} from outside it, wrapped in as many wraps crediting {destination}, and {destination} recorded {n} identical deposits of that amount of WETH, so each of those transfers paid one of them",
                        w.others + 1
                    ),
                };
                writeln!(
                    out,
                    "              the record does not name the depositor: {paired}; {destination}'s contracts passed on what they took (on-chain facts; the bridge takes each record's amount from its caller in one transfer, per its contracts)"
                )?;
            }
            if let Some(w) = wrap.as_ref().filter(|_| !wormhole) {
                let one_of = if w.others > 0 {
                    format!(
                        "; one of {} wraps of this amount in the transaction: which one wrapped this transfer's ether is not known",
                        w.others + 1
                    )
                } else {
                    String::new()
                };
                writeln!(
                    out,
                    "              the record is of WETH: {}, a contract of {destination}, wrapped the ether first (on-chain fact: WETH's Deposit event, log {}, contract {}){one_of}",
                    w.credited, w.index, w.weth
                )?;
            }
            if let Some(c) = &deposit.to_chain {
                // The chain id is the record's (a fact); its name is the protocol's own list
                // (an attribution, ADR-0030, ADR-0031).
                let name = ct_core::to_chain_name(deposit.protocol, c.id)
                    .map(|(n, list)| format!(" ({n} per {list}, an attribution)"))
                    .unwrap_or_default();
                if c.numbering == ct_core::ChainNumbering::Wormhole {
                    writeln!(
                        out,
                        "              into Wormhole chain {}{name}: the chain id the record names (on-chain fact), in Wormhole's own numbering, not an EIP-155 chain id",
                        c.id
                    )?;
                } else {
                    writeln!(
                        out,
                        "              into chain {}{name}: the chain id the record names (on-chain fact)",
                        c.id
                    )?;
                }
                if let Some(contract) = &c.contract {
                    writeln!(
                        out,
                        "              recipient and amount from the request of {contract}, the contract Ethereum's Bridgehub names for chain {} at that block (on-chain fact)",
                        c.id
                    )?;
                }
            }
            if let Some(t) = &deposit.remote_token {
                writeln!(out, "              token there {t}")?;
            }
            if let Some(f) = deposit.fee.stated {
                let refund = deposit
                    .fee
                    .refund_to
                    .as_ref()
                    .map(|r| format!("; what it does not use is refunded to {r}"))
                    .unwrap_or_default();
                // The fee is in the deposited asset (ADR-0028, ADR-0031).
                let to = match deposit.protocol {
                    ct_core::BridgeProtocol::Hop => ", the relayer's on the other chain",
                    ct_core::BridgeProtocol::HopCctp => ", to Hop's fee collector on Ethereum",
                    _ if wormhole => {
                        ", for whoever redeems it on the other chain, none if the recipient redeems it itself (Wormhole's EVM token bridge code; other chains' code not read)"
                    }
                    _ => "",
                };
                writeln!(
                    out,
                    "              fee {} recorded with the deposit (paid in the same transfer{to}{refund})",
                    units(&x.asset, f)
                )?;
            }
            if deposit.fee.unstated {
                writeln!(
                    out,
                    "              the transfer also paid a fee the record does not state"
                )?;
            }
            if *identical > 0 {
                writeln!(
                    out,
                    "              {identical} other identical deposit(s) in the transaction (recipient, chain, token, amount, fee, swap asked): the record shown (its log, and any withdrawal id) is one of them, which one is this transfer's is not known"
                )?;
            }
            if deposit.protocol == ct_core::BridgeProtocol::HopCctp {
                writeln!(
                    out,
                    "              the rest is burned through Circle's CCTP for the recipient there (Circle's DepositForBurn in the same transaction, an on-chain fact)"
                )?;
            }
            if deposit.protocol == ct_core::BridgeProtocol::Hop {
                writeln!(
                    out,
                    "              there Hop mints its own token for the recipient, swapped in Hop's pool for the chain's token when the deposit asks for a swap: what arrives can differ (Hop's contracts)"
                )?;
            }
            // ADR-0032: Synapse's nodes are to pay on the other chain; nothing on Ethereum
            // makes them.
            match deposit.protocol {
                ct_core::BridgeProtocol::Synapse => writeln!(
                    out,
                    "              Synapse's design (its contracts' notes): its nodes, run off-chain, are to pay the recipient there in Synapse's token for the asset, less a fee they choose: what arrives can differ, and nothing on Ethereum makes them pay"
                )?,
                ct_core::BridgeProtocol::SynapseAndSwap => writeln!(
                    out,
                    "              Synapse's design (its contracts' notes): its nodes, run off-chain, are to pay the recipient there in Synapse's token for the asset, less a fee they choose, and to try the swap the record asks for: what arrives can differ, and nothing on Ethereum makes them pay"
                )?,
                _ => {}
            }
            if wormhole {
                writeln!(
                    out,
                    "              Wormhole's design (its whitepaper): its guardians, run off-chain, are to sign the message, and someone must then redeem it with Wormhole's token bridge on the other chain: nothing on Ethereum makes them, and this app does not look for it"
                )?;
            }
            if let Some(s) = &deposit.swap {
                let pool = s
                    .indexes
                    .map(|[a, b]| format!(", from token {a} to token {b} of Synapse's pool there"))
                    .unwrap_or_default();
                writeln!(
                    out,
                    "              the record asks for a swap there: at least {} in base units of the token there, by {} (its deadline as recorded){pool} (on-chain fact: what the record states, not what happens there)",
                    s.min_out, s.deadline
                )?;
            }
        }
        BridgeOutcome::Ambiguous { recipients } => writeln!(
            out,
            "              not known which deposit: the records that match it differ (recipients {})",
            recipients.join(", ")
        )?,
        BridgeOutcome::NotRecorded { reason } => {
            writeln!(out, "              no deposit record read: {reason}")?
        }
    }
    match &x.arrival {
        Some(ArrivalOutcome::Arrived(a)) => {
            let found_by = match &x.outcome {
                BridgeOutcome::Recorded { deposit, .. } if deposit.withdrawal.is_some() => {
                    "the transaction in which the portal or outbox finalized this withdrawal"
                }
                _ => "the transaction this deposit's records derive",
            };
            writeln!(
                out,
                "      arrived {} to {} on {} in {} (block {}; on-chain fact of {}: {found_by})",
                units(&a.asset, a.amount),
                a.recipient,
                a.chain.display_name(),
                a.tx_hash,
                a.block_height,
                a.chain.display_name()
            )?;
            let cmd = match a.chain {
                ct_core::Chain::Arbitrum => "arb",
                ct_core::Chain::Optimism => "op",
                ct_core::Chain::Base => "base",
                _ => "eth",
            };
            let token = a
                .asset
                .contract
                .as_ref()
                .map(|c| format!(" --token {c}"))
                .unwrap_or_default();
            writeln!(
                out,
                "              continue there: chaintrail {cmd} trace {} --to {}{token}",
                a.tx_hash, a.recipient
            )?;
        }
        Some(ArrivalOutcome::NotDelivered {
            chain,
            tx_hash,
            reason,
        }) => writeln!(
            out,
            "      not delivered on {} ({tx_hash}): {reason}",
            chain.display_name()
        )?,
        Some(ArrivalOutcome::Unknown { reason }) => {
            writeln!(out, "      arrival not known: {reason}")?
        }
        None => {}
    }
    Ok(())
}

fn render(r: &AccountTraceReport, source: &str) -> Result<String> {
    let mut out = String::new();
    let dir = match r.direction {
        Direction::Forward => "Forward trace (where did it go?)",
        Direction::Backward => "Backward trace (where did it come from?)",
    };
    writeln!(out, "{dir} on {}", r.chain)?;
    writeln!(out, "Seed      {}", r.seed)?;
    writeln!(out, "Amount    {}", units(&r.seed_asset, r.seed_amount))?;
    writeln!(
        out,
        "Rule      {} · max {} hops · max {} addresses · history limit {} · ignore branches under {}",
        r.allocation,
        r.config.max_hops,
        r.config.max_addresses,
        r.config.max_history,
        units(&r.seed_asset, r.min_amount)
    )?;
    if let Some(h) = r.config.as_of_height {
        writeln!(
            out,
            "As of     block {h}: later transactions are ignored (address activity is today's)"
        )?;
    }
    writeln!(
        out,
        "Work      {} address histories, {} requests, {} address checks via {source}",
        r.stats.histories, r.stats.requests, r.stats.addresses_checked
    )?;
    writeln!(out)?;
    writeln!(
        out,
        "{}",
        match r.direction {
            Direction::Forward => "LEADS: where the funds ended up",
            Direction::Backward => "LEADS: where the funds came from",
        }
    )?;
    let (open, found): (Vec<&AccountLead>, Vec<&AccountLead>) = r
        .leads
        .iter()
        .partition(|l| matches!(l.kind, LeadKind::Unexplored { .. }));
    if found.is_empty() {
        writeln!(out, "  (none found within the limits)")?;
    }
    for (n, l) in found.iter().enumerate() {
        render_lead(&mut out, n + 1, l, r)?;
    }
    if !open.is_empty() {
        let total: u128 = open.iter().map(|l| l.seed_equivalent).sum();
        writeln!(out)?;
        writeln!(
            out,
            "NOT FOLLOWED: {} in {} branch(es), {} of the funds",
            units(&r.seed_asset, total),
            open.len(),
            share(total, r.seed_amount)
        )?;
        for l in open.iter().take(5) {
            writeln!(
                out,
                "  {:>24}  {}  ({})",
                units(&l.asset, l.amount),
                l.address
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                l.title.trim_start_matches("Not followed: ")
            )?;
        }
        if open.len() > 5 {
            writeln!(out, "  … {} more (use --json for all)", open.len() - 5)?;
        }
        writeln!(
            out,
            "  Raise --max-hops / --max-addresses / --max-history, or trace a branch on its own."
        )?;
    }
    if !r.labels_seen.is_empty() {
        writeln!(out)?;
        writeln!(out, "LABELLED ADDRESSES SEEN")?;
        for l in &r.labels_seen {
            writeln!(
                out,
                "  {}  {} ({}, {} confidence)",
                l.address,
                l.entity,
                l.category.as_str(),
                l.claim.confidence()
            )?;
        }
    }
    writeln!(out)?;
    let leads: u128 = r.leads.iter().map(|l| l.seed_equivalent).sum();
    writeln!(
        out,
        "Accounting  leads {} + fees {} + small branches {} = {}{}",
        units(&r.seed_asset, leads),
        units(&r.seed_asset, r.stats.fees),
        units(&r.seed_asset, r.stats.below_threshold),
        units(&r.seed_asset, r.accounted()),
        if r.config.rule.conserves() {
            String::new()
        } else {
            " (poison: an upper bound, amounts can add up to more)".into()
        }
    )?;
    if r.stats.swaps > 0 {
        writeln!(
            out,
            "Swaps       {} (amounts after a swap stand for a share of the traced amount)",
            r.stats.swaps
        )?;
    }
    if r.stats.shortfalls > 0 {
        writeln!(
            out,
            "Note        {} address(es) spent more than their transfer history shows coming in (rewards, withdrawals): counted as untraced funds",
            r.stats.shortfalls
        )?;
    }
    if r.stats.unlisted_placed > 0 {
        writeln!(
            out,
            "Note        at {} address(es) ether the source does not list (paid by contracts) was placed by the balance at blocks: {}",
            r.stats.unlisted_placed,
            match r.direction {
                Direction::Forward => "what is not traced funds counts as untraced funds there",
                Direction::Backward =>
                    "what the traced funds took from it ends there, since who paid it is not listed",
            }
        )?;
    }
    if r.stats.budget_exhausted {
        writeln!(
            out,
            "Note        address budget used up; raise --max-addresses to go further"
        )?;
    }
    writeln!(
        out,
        "Caution     inferred leads are leads, not proof. Verify each one before acting."
    )?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ct_trace::NoLabels;
    use ct_trace::account::testing::{MemoryAccount, atx, eth, hash, token};

    #[test]
    fn amounts_parse_exactly() {
        assert_eq!(parse_units("1", 18).unwrap(), 10u128.pow(18));
        assert_eq!(parse_units("0.5", 6).unwrap(), 500_000);
        assert_eq!(parse_units("0,000001", 6).unwrap(), 1);
        assert!(parse_units("0.0000001", 6).is_err());
        assert!(parse_units("1e3", 6).is_err());
        // Commas as the app's forms read them: thousands in groups of three, or a decimal
        // comma; anything else is refused, never guessed.
        assert_eq!(parse_units("1,000", 6).unwrap(), 1_000_000_000);
        assert_eq!(parse_units("1,000.5", 6).unwrap(), 1_000_500_000);
        assert_eq!(parse_units("1,000,000", 0).unwrap(), 1_000_000);
        assert_eq!(parse_units("1,5", 6).unwrap(), 1_500_000);
        assert_eq!(parse_units("1,0000", 6).unwrap(), 1_000_000);
        assert!(parse_units("1,,0", 6).is_err());
        assert!(parse_units("1,5.5", 6).is_err());
        assert!(parse_units("0,5", 0).is_err());
        assert!(parse_units("", 6).is_err());
    }

    #[test]
    fn rules_parse() {
        assert_eq!(parse_rule("FIFO").unwrap(), AllocationRule::Fifo);
        assert_eq!(parse_rule("pro_rata").unwrap(), AllocationRule::ProRata);
        assert!(parse_rule("random").is_err());
    }

    #[tokio::test]
    async fn renders_a_trace() {
        let tok = token(500);
        let p = MemoryAccount::new([
            atx(
                1,
                100,
                0,
                &eth(1),
                0,
                &[(eth(1), eth(2), tok.clone(), 5_000_000)],
            ),
            atx(
                2,
                101,
                0,
                &eth(2),
                0,
                &[(eth(2), eth(3), tok.clone(), 5_000_000)],
            ),
        ]);
        let args = AccountTraceArgs {
            chain: Chain::Ethereum,
            hash: hash(1),
            to: eth(2).to_string(),
            token: Some(eth(500).to_string()),
            backward: false,
            max_hops: 8,
            max_addresses: 60,
            max_history: 2_000,
            min: Some("0.000001".into()),
            rule: "pro-rata".into(),
            no_address_checks: false,
            record: None,
            as_of: None,
            verify: false,
        };
        let text = account_trace(&p, &NoLabels, args, false).await.unwrap();
        assert!(text.contains("Amount    5 TOK"), "{text}");
        assert!(text.contains("Funds at rest"), "{text}");
        assert!(text.contains("= 5 TOK"), "{text}");
    }
}
