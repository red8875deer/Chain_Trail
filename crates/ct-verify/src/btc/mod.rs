//! Bitcoin: facts proved from raw transactions, Merkle proofs and block headers.

mod check;
pub mod header;
pub mod raw;
pub mod script;
pub mod source;

pub use check::{TIP_MARGIN_BLOCKS, verify_recording, verify_recording_stoppable};
pub use source::{EsploraProofs, ProofSource};
