//! The EVM networks read through Alchemy and checked through Infura: Ethereum and its rollups
//! Arbitrum One, OP Mainnet and Base (ADR-0026). One key of each serves every network.

use ct_core::Chain;

/// What differs between the EVM networks for reading and checking them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    pub chain: Chain,
    /// Alchemy's host for the network: the key goes only here.
    pub alchemy_host: &'static str,
    /// Infura's host for the network.
    pub infura_host: &'static str,
    /// The wrapped-ether contract when it is WETH9-like: wrapping and unwrapping log
    /// `Deposit`/`Withdrawal` and no `Transfer` (ADR-0021). `None` where the wrapped ether
    /// mints and burns with `Transfer` logs (Arbitrum's aeWETH), an ordinary token.
    pub weth9: Option<&'static str>,
    /// Whether Alchemy's Transfers API lists internal transfers (ether moved by contracts)
    /// here. Where it does not, native histories are checked against the balance and what
    /// the balance shows that the list does not is reported, never guessed (ADR-0026).
    pub lists_internal: bool,
}

pub const ETHEREUM: Network = Network {
    chain: Chain::Ethereum,
    alchemy_host: "eth-mainnet.g.alchemy.com",
    infura_host: "mainnet.infura.io",
    weth9: Some("0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2"),
    lists_internal: true,
};

pub const ARBITRUM: Network = Network {
    chain: Chain::Arbitrum,
    alchemy_host: "arb-mainnet.g.alchemy.com",
    infura_host: "arbitrum-mainnet.infura.io",
    weth9: None,
    lists_internal: false,
};

pub const OPTIMISM: Network = Network {
    chain: Chain::Optimism,
    alchemy_host: "opt-mainnet.g.alchemy.com",
    infura_host: "optimism-mainnet.infura.io",
    weth9: Some(OP_STACK_WETH),
    lists_internal: false,
};

pub const BASE: Network = Network {
    chain: Chain::Base,
    alchemy_host: "base-mainnet.g.alchemy.com",
    infura_host: "base-mainnet.infura.io",
    weth9: Some(OP_STACK_WETH),
    lists_internal: true,
};

/// WETH9 predeployed at the same address on every OP Stack chain.
pub const OP_STACK_WETH: &str = "0x4200000000000000000000000000000000000006";

impl Network {
    pub const ALL: [Network; 4] = [ETHEREUM, ARBITRUM, OPTIMISM, BASE];

    /// The network of an EVM chain; `None` for Bitcoin and Tron.
    pub fn of(chain: Chain) -> Option<Network> {
        Self::ALL.into_iter().find(|n| n.chain == chain)
    }

    /// Alchemy's JSON-RPC endpoint (the key is sent in a header, never in the URL).
    pub fn alchemy_url(&self) -> String {
        format!("https://{}/v2", self.alchemy_host)
    }

    /// Infura's JSON-RPC endpoint (the key is sent in a header, never in the URL).
    pub fn infura_url(&self) -> String {
        format!("https://{}/v3", self.infura_host)
    }

    /// Whether the network is a rollup whose balances are checked against its histories.
    pub fn is_rollup(&self) -> bool {
        self.chain != Chain::Ethereum
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_evm_chain_has_a_network() {
        for c in Chain::ALL {
            assert_eq!(Network::of(c).map(|n| n.chain), c.is_evm().then_some(c));
        }
        assert_eq!(Network::of(Chain::Base).unwrap().weth9, Some(OP_STACK_WETH));
    }
}
