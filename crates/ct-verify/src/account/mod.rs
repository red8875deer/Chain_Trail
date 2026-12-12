//! Ethereum and Tron: facts cross-checked against second sources (ADR-0015). Account chains
//! offer no cheap proof of a transaction's effects, so a fact is agreed when an independent
//! source confirms it and none contradicts it.

mod arrivals;
mod check;
pub mod eth;
pub mod facts;
pub mod tron;

pub use arrivals::verify_arrivals;
pub use check::{verify_account_recording, verify_account_recording_stoppable};
pub use facts::{
    Activity, Delivery, DepositFact, FactSource, HistoryFacts, Listed, ListedFee, Move, Sees, Span,
    TxFacts, UnaddressedFact,
};
