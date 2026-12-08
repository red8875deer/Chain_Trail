//! Where a bridge deposit arrived (ADR-0026): each deposit a trace recorded is looked up on
//! the chain it went to by the transaction its own records derive (`BridgeDeposit::arrival`),
//! never by amount or time. An arrival is a fact of that chain; the trace there is a new
//! trace, started at the recipient.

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

/// Readers of the rollups, one per chain (Alchemy, ADR-0026).
pub struct RollupArrivals {
    readers: Vec<ct_providers::Alchemy>,
}

impl RollupArrivals {
    pub fn new(readers: Vec<ct_providers::Alchemy>) -> Self {
        RollupArrivals { readers }
    }
}

#[async_trait]
impl ArrivalReader for RollupArrivals {
    async fn arrival(&self, d: &BridgeDeposit) -> ArrivalOutcome {
        let Some(r) = &d.arrival else {
            return ArrivalOutcome::Unknown {
                reason: ct_providers::alchemy::underived_reason(d),
            };
        };
        let Some(reader) = self
            .readers
            .iter()
            .find(|a| ct_providers::AccountProvider::chain(*a) == r.chain)
        else {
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
            let BridgeOutcome::Recorded { deposit, .. } = &exit.outcome else {
                continue;
            };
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
        _ => &[],
    }
}
