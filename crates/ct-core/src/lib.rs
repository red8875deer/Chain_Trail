//! ChainTrail domain model.
//!
//! Pure types with no I/O. Every other crate converts its data into these types.
//! See `docs/ARCHITECTURE.md` for how they fit together.

pub mod address;
pub mod amount;
pub mod asset;
pub mod bridge;
pub mod chain;
pub mod claim;
pub mod entity;
pub mod time;
pub mod transfer;
pub mod utxo;

pub use address::{Address, AddressError};
pub use amount::Amount;
pub use asset::Asset;
pub use bridge::{
    ArrivalOutcome, ArrivalRef, BridgeArrival, BridgeDeposit, BridgeProtocol, ChainNumbering,
    DepositFee, HOP_CHAINS, SwapAsk, ToChain, WORMHOLE_CHAINS, WithdrawalRef, WormholeMessage,
    WormholeOrigin, WormholePayload, ZKSYNC_CHAINS, l1_to_l2_alias, to_chain_name, word_decimal,
    zksync_chain_name,
};
pub use chain::Chain;
pub use claim::{Claim, Confidence};
pub use entity::{EntityCategory, Label, LabelLookup};
pub use transfer::{
    AccountSummary, AccountTx, ChainPosition, FeePayment, HistoryPage, MethodBasis, MethodName,
    TokenBalance, Transfer, TransferKind, UnaddressedNative, UnlistedNative,
};
pub use utxo::{AddressSummary, BlockRef, OutputSpend, ScriptType, TxInput, TxOutput, UtxoTx};
