//! Where a bridge deposit arrived (ADR-0026): each deposit a trace recorded is looked up on
//! the chain it went to by the transaction its own records derive (`BridgeDeposit::arrival`),
//! never by amount or time. A withdrawal from a rollup is looked up on Ethereum by what its
//! portal or outbox knows it by (`BridgeDeposit::withdrawal`, ADR-0027). An arrival is a fact
//! of that chain; the trace there is a new trace, started at the recipient.

use async_trait::async_trait;
use ct_core::{ArrivalOutcome, BridgeArrival, BridgeDeposit, Chain};

use super::report::{AccountTraceReport, BridgeOutcome};

/// Reads what the chain a deposit went to shows for it.
#[async_trait]
pub trait ArrivalReader: Send + Sync {
    /// `Unknown` (with the reason) when it cannot tell, including when the chain cannot be
    /// read.
    async fn arrival(&self, deposit: &BridgeDeposit) -> ArrivalOutcome;
}

/// Readers of the chains bridged funds reach, one per chain (Alchemy): the rollups for
/// deposits from Ethereum (ADR-0026), Ethereum for withdrawals (ADR-0027).
pub struct BridgeArrivals {
    readers: Vec<ct_providers::Alchemy>,
}

impl BridgeArrivals {
    pub fn new(readers: Vec<ct_providers::Alchemy>) -> Self {
        BridgeArrivals { readers }
    }

    fn reader(&self, chain: Chain) -> Option<&ct_providers::Alchemy> {
        self.readers
            .iter()
            .find(|a| ct_providers::AccountProvider::chain(*a) == chain)
    }
}

#[async_trait]
impl ArrivalReader for BridgeArrivals {
    async fn arrival(&self, d: &BridgeDeposit) -> ArrivalOutcome {
        if let Some(w) = &d.withdrawal {
            let Some(reader) = self.reader(w.chain) else {
                return ArrivalOutcome::Unknown {
                    reason: format!("{} is not read here", w.chain.display_name()),
                };
            };
            return match reader.finalization(d).await {
                Ok(o) => o,
                Err(e) => ArrivalOutcome::Unknown {
                    reason: format!("{} could not be read: {e}", w.chain.display_name()),
                },
            };
        }
        let Some(r) = &d.arrival else {
            return ArrivalOutcome::Unknown {
                reason: ct_providers::alchemy::underived_reason(d),
            };
        };
        let Some(reader) = self.reader(r.chain) else {
            return ArrivalOutcome::Unknown {
                reason: format!("{} is not read here", r.chain.display_name()),
            };
        };
        match reader.arrival(d).await {
            Ok(o) => o,
            Err(e) => ArrivalOutcome::Unknown {
                reason: format!("{} could not be read: {e}", r.chain.display_name()),
            },
        }
    }
}

/// Look up every deposit the report recorded on the chain it went to, and keep each
/// arrival's outcome with its bridge exit. Returns the arrivals found (for the recording,
/// so "Verify facts" can check them on that chain).
pub async fn read_arrivals(
    report: &mut AccountTraceReport,
    reader: &dyn ArrivalReader,
) -> Vec<BridgeArrival> {
    let mut found = Vec::new();
    for lead in &mut report.leads {
        for exit in &mut lead.bridge_exits {
            let BridgeOutcome::Recorded {
                deposit, identical, ..
            } = &exit.outcome
            else {
                continue;
            };
            // Identical records each have their own transaction there (derived from their
            // position, or their own withdrawal id): which one is this transfer's is not
            // known, so none is read as its arrival.
            if *identical > 0 && (deposit.arrival.is_some() || deposit.withdrawal.is_some()) {
                let (what, there) = match &deposit.withdrawal {
                    Some(w) => ("withdrawals", w.chain),
                    None => (
                        "deposits",
                        deposit
                            .arrival
                            .as_ref()
                            .map_or(Chain::Ethereum, |r| r.chain),
                    ),
                };
                exit.arrival = Some(ArrivalOutcome::Unknown {
                    reason: format!(
                        "the transaction has {} identical {what}, each with its own transaction \
                         on {}: which of them is this transfer's is not known",
                        identical + 1,
                        there.display_name()
                    ),
                });
                continue;
            }
            let o = reader.arrival(deposit).await;
            if let ArrivalOutcome::Arrived(a) = &o
                && !found.contains(a)
            {
                found.push(a.clone());
            }
            exit.arrival = Some(o);
        }
    }
    found
}

/// The chains whose arrivals a trace on `chain` can look up.
pub fn arrival_chains(chain: Chain) -> &'static [Chain] {
    match chain {
        Chain::Ethereum => &Chain::ROLLUPS,
        Chain::Arbitrum | Chain::Optimism | Chain::Base => &[Chain::Ethereum],
        _ => &[],
    }
}
