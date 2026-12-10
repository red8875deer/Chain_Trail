use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A supported blockchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Chain {
    Bitcoin,
    Ethereum,
    Tron,
    /// Arbitrum One, an Ethereum rollup (chain id 42161).
    Arbitrum,
    /// OP Mainnet (formerly Optimism), an OP Stack rollup (chain id 10).
    Optimism,
    /// Base, an OP Stack rollup (chain id 8453).
    Base,
}

impl Chain {
    pub const ALL: [Chain; 6] = [
        Chain::Bitcoin,
        Chain::Ethereum,
        Chain::Tron,
        Chain::Arbitrum,
        Chain::Optimism,
        Chain::Base,
    ];

    /// The Ethereum rollups (ADR-0026): Ethereum addresses, ether as the native coin.
    pub const ROLLUPS: [Chain; 3] = [Chain::Arbitrum, Chain::Optimism, Chain::Base];

    /// Whether addresses and transactions have Ethereum's form (`0x` hex): Ethereum and its
    /// rollups.
    pub fn is_evm(self) -> bool {
        matches!(
            self,
            Chain::Ethereum | Chain::Arbitrum | Chain::Optimism | Chain::Base
        )
    }

    /// Whether the chain is an OP Stack rollup (OP Mainnet, Base).
    pub fn is_op_stack(self) -> bool {
        matches!(self, Chain::Optimism | Chain::Base)
    }

    /// EIP-155 chain id of an EVM chain.
    pub fn evm_chain_id(self) -> Option<u64> {
        match self {
            Chain::Ethereum => Some(1),
            Chain::Arbitrum => Some(42161),
            Chain::Optimism => Some(10),
            Chain::Base => Some(8453),
            Chain::Bitcoin | Chain::Tron => None,
        }
    }

    /// Name for people: "Ethereum", "Arbitrum One", "OP Mainnet", …
    pub fn display_name(self) -> &'static str {
        match self {
            Chain::Bitcoin => "Bitcoin",
            Chain::Ethereum => "Ethereum",
            Chain::Tron => "Tron",
            Chain::Arbitrum => "Arbitrum One",
            Chain::Optimism => "OP Mainnet",
            Chain::Base => "Base",
        }
    }

    /// Symbol of the chain's native asset.
    pub fn native_symbol(self) -> &'static str {
        match self {
            Chain::Bitcoin => "BTC",
            Chain::Ethereum | Chain::Arbitrum | Chain::Optimism | Chain::Base => "ETH",
            Chain::Tron => "TRX",
        }
    }

    /// Decimals of the chain's native asset (sats, wei, sun).
    pub fn native_decimals(self) -> u8 {
        match self {
            Chain::Bitcoin => 8,
            Chain::Ethereum | Chain::Arbitrum | Chain::Optimism | Chain::Base => 18,
            Chain::Tron => 6,
        }
    }

    /// Whether the chain uses the UTXO model (as opposed to accounts).
    pub fn is_utxo(self) -> bool {
        matches!(self, Chain::Bitcoin)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Chain::Bitcoin => "bitcoin",
            Chain::Ethereum => "ethereum",
            Chain::Tron => "tron",
            Chain::Arbitrum => "arbitrum",
            Chain::Optimism => "optimism",
            Chain::Base => "base",
        }
    }
}

impl fmt::Display for Chain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("unknown chain: {0}")]
pub struct UnknownChain(pub String);

impl FromStr for Chain {
    type Err = UnknownChain;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "bitcoin" | "btc" => Ok(Chain::Bitcoin),
            "ethereum" | "eth" => Ok(Chain::Ethereum),
            "tron" | "trx" => Ok(Chain::Tron),
            "arbitrum" | "arb" | "arbitrum one" | "arbitrum-one" => Ok(Chain::Arbitrum),
            "optimism" | "op" | "op mainnet" | "op-mainnet" => Ok(Chain::Optimism),
            "base" => Ok(Chain::Base),
            _ => Err(UnknownChain(s.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_display_round_trip() {
        for chain in Chain::ALL {
            assert_eq!(chain.as_str().parse::<Chain>().unwrap(), chain);
        }
        assert_eq!("BTC".parse::<Chain>().unwrap(), Chain::Bitcoin);
        assert!("solana".parse::<Chain>().is_err());
        assert_eq!("op".parse::<Chain>().unwrap(), Chain::Optimism);
        assert!(
            Chain::ROLLUPS
                .iter()
                .all(|c| c.is_evm() && c.native_symbol() == "ETH")
        );
        assert!(!Chain::Arbitrum.is_op_stack() && Chain::Base.is_op_stack());
    }
}
