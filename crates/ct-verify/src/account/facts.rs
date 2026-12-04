//! What a second source says a transaction did, in a form every account-chain source can
//! give, and the interface of such a source.

use async_trait::async_trait;
use ct_core::{Chain, TransferKind};
use ct_providers::Result;

/// One value movement: who paid whom, which asset, how much.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub kind: TransferKind,
    pub from: String,
    pub to: String,
    /// Token contract; `None` for the native coin.
    pub token: Option<String>,
    pub amount: u128,
    /// Confirms a matching claim, but its absence from a history is not a gap (e.g. wrapped
    /// ether deposits, which only some indexers list as transfers).
    pub optional: bool,
}

/// Which kinds of movement a source can see in a transaction (a node without traces sees
/// no internal transfers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sees {
    pub native: bool,
    pub internal: bool,
    pub token: bool,
}

impl Sees {
    pub fn kind(&self, k: &TransferKind) -> bool {
        match k {
            TransferKind::Native => self.native,
            TransferKind::Internal => self.internal,
            TransferKind::Token => self.token,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxFacts {
    pub block_height: u64,
    /// Unix seconds.
    pub time: Option<u64>,
    pub tx_index: Option<u32>,
    pub success: bool,
    /// The sender: the fee payer.
    pub from: Option<String>,
    /// Native base units.
    pub fee: Option<u128>,
    pub moves: Vec<Move>,
    pub sees: Sees,
}

#[async_trait]
pub trait FactSource: Send + Sync {
    fn name(&self) -> &str;
    fn chain(&self) -> Chain;
    /// The transaction as this source sees it. `Ok(None)` only when the source can tell the
    /// transaction is not on its chain (`block`: the block the trace's data names), never
    /// because its history does not reach that far (that is an error).
    async fn tx(&self, hash: &str, block: Option<u64>) -> Result<Option<TxFacts>>;
    /// Whether the address holds contract code now.
    async fn is_contract(&self, address: &str) -> Result<bool>;
}

/// The last 20 bytes of a 32-byte hex word (an indexed address topic).
pub(crate) fn word_address(word: &str) -> Option<[u8; 20]> {
    let w = word.trim_start_matches("0x");
    if w.len() != 64 || !w[..24].bytes().all(|b| b == b'0') {
        return None;
    }
    hex::decode(&w[24..]).ok()?.try_into().ok()
}

/// A hex number (with or without `0x`) as u128; `None` if it does not fit.
pub(crate) fn hex_u128(s: &str) -> Option<u128> {
    let s = s.trim_start_matches("0x");
    let s = s.trim_start_matches('0');
    if s.is_empty() {
        return Some(0);
    }
    if s.len() > 32 {
        return None;
    }
    u128::from_str_radix(s, 16).ok()
}
