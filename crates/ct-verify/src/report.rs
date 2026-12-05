//! The outcome of a verification: what was checked, how, and every problem found.

use ct_core::Chain;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The data the trace used is wrong: its result must not be relied on.
    Mismatch,
    /// Could not be checked (a source failed, the sources disagree, or no proof exists).
    Unverified,
    /// Changed since the trace in a way the chain allows (spent since, confirmed since);
    /// the trace stands as of its tip.
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: Severity,
    /// What it is about: a txid, `txid:vout`, an address.
    pub subject: String,
    pub detail: String,
}

/// How the facts of one kind were checked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub checked: u32,
    /// Proved from the chain's own data (hashes, Merkle proofs, proof of work).
    pub proved: u32,
    /// Confirmed by every source agreeing (where no proof exists, e.g. "unspent").
    pub agreed: u32,
    pub mismatched: u32,
    pub unverified: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    pub chain: Chain,
    /// The sources the facts were checked against.
    pub sources: Vec<String>,
    /// Unix seconds.
    pub verified_at: u64,
    /// The chain tip the trace recorded, against which "unspent" is judged.
    pub trace_tip: Option<u64>,
    pub transactions: Tally,
    pub spends: Tally,
    pub addresses: Tally,
    /// Address histories the trace read, each checked whole against a second source's list.
    #[serde(default)]
    pub histories: Tally,
    pub findings: Vec<Finding>,
    /// Kinds of fact this verification cannot check yet: until there are none, it has not
    /// shown that every fact is right.
    #[serde(default)]
    pub gaps: Vec<String>,
}

impl Verification {
    pub fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == severity)
            .count()
    }

    /// Every fact checked, and none wrong.
    pub fn passed(&self) -> bool {
        self.count(Severity::Mismatch) == 0
            && self.count(Severity::Unverified) == 0
            && self.gaps.is_empty()
    }
}

/// Progress of a verification: facts checked so far of all to check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}
