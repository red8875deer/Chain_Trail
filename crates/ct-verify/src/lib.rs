//! Independent checks of the facts a trace relied on (ADR-0015).
//!
//! This is separate code from the trace engine and from the providers' parsing: it reads the
//! chain's raw data itself, so one bug cannot both produce a wrong fact and pass it. Facts are
//! proved where the chain allows (Bitcoin: hashes, Merkle proofs, proof of work) and otherwise
//! confirmed by independent sources agreeing; a disagreement is reported, never resolved by
//! picking one answer.

pub mod account;
pub mod btc;
mod report;

pub use report::{Finding, Progress, Severity, Tally, Verification};
