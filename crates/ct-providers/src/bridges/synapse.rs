//! Synapse's bridge on Ethereum (ADR-0032; `contracts/bridge/SynapseBridge.sol` of
//! synapsecns/synapse-contracts, and the exact-match sources on Sourcify of each implementation
//! its proxy has run, which the reader confirms by the proxy's implementation slot). `deposit`
//! and `depositAndSwap` record `TokenDeposit` or `TokenDepositAndSwap` and then take `amount`
//! of `token` from their caller (the user, or Synapse's zap or router passing the user's funds
//! on); the bridge keeps it. The first implementation's `depositETH` records ether as the zero
//! address and keeps the call's value, which must be the amount. No fee is taken on Ethereum.
//! By Synapse's design (its contracts' notes) its nodes, run off-chain, are to pay the
//! recipient on the other chain in Synapse's token for the asset, less a fee they choose, and
//! to try the swap a record asks for; nothing on Ethereum makes them. Neither record names the
//! caller. The redeem records burn the caller's tokens instead (nothing enters the bridge): not
//! read.

use ct_core::{BridgeDeposit, BridgeProtocol, Chain, DepositFee, SwapAsk, ToChain, word_decimal};
use serde_json::Value;

use super::{hex_address, topics, word_u128, words};
use crate::evm::word_address;

/// `TokenDeposit(address indexed to, uint256 chainId, address token, uint256 amount)`.
pub(crate) const SYNAPSE_DEPOSIT: &str =
    "0xda5273705dbef4bf1b902a131c2eac086b7e1476a8ab0cb4da08af1fe1bd8e3b";
/// `TokenDepositAndSwap(address indexed to, uint256 chainId, address token, uint256 amount,
/// uint8 tokenIndexFrom, uint8 tokenIndexTo, uint256 minDy, uint256 deadline)`.
pub(crate) const SYNAPSE_DEPOSIT_AND_SWAP: &str =
    "0x79c15604b92ef54d3f61f0c40caab8857927ca3d5092367163b4562c1699eb5f";

const ZERO: &str = "0x0000000000000000000000000000000000000000";

/// EIP-1967's implementation slot (keccak256 of `eip1967.proxy.implementation`, less one),
/// where Synapse's bridge proxy keeps the implementation it runs.
pub(crate) const IMPLEMENTATION_SLOT: &str =
    "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";

/// The implementations of Synapse's bridge whose source was checked (each an exact match on
/// Sourcify, 2026-12-09): `deposit` and `depositAndSwap` record and then take `amount` of the
/// token from their caller; the first one's `depositETH` takes the call's value, which must be
/// the amount. Records are read only where the proxy ran one of them (ADR-0032).
pub(crate) const SYNAPSE_IMPLEMENTATIONS: [&str; 7] = [
    "0x7875af1a6878bda1c129a4e2356a3fd040418be5",
    "0x1622b32113bd2dfe1d92b30da7fb68b7e5fa81b2",
    "0x36829ba54e6a0f11fb6e5a45ac5ad2742ec86a0b",
    "0x64f80a3b1ac0d394d652df0becfbea9db2320782",
    "0x472822517a019e1eed4533de2d800719057716f1",
    "0x31fe393815822edacbd81c2262467402199efd0d",
    "0x5b0000258c622551a1c7c45b9f860ef90200005b",
];

/// The deposit a `TokenDeposit` or `TokenDepositAndSwap` records: `amount` of `token` for
/// `to`, on the chain by id. No depositor and no fee.
pub(super) fn token_deposit(
    l: &Value,
    contract: &ct_core::Address,
    index: u32,
) -> Option<BridgeDeposit> {
    let t = topics(l);
    let w = words(l)?;
    let swap = t.first()?.eq_ignore_ascii_case(SYNAPSE_DEPOSIT_AND_SWAP);
    // `to` is the only indexed field; chainId, token, amount (and the swap's four) in data.
    if t.len() != 2 || w.len() != if swap { 7 } else { 3 } {
        return None;
    }
    // The swap's terms: token indexes (`uint8`) in Synapse's pool there, minDy, deadline.
    let swap_ask = if swap {
        Some(SwapAsk {
            indexes: Some([
                u8::try_from(word_u128(&w[3])?).ok()?,
                u8::try_from(word_u128(&w[4])?).ok()?,
            ]),
            min_out: word_decimal(&w[5])?,
            deadline: word_decimal(&w[6])?,
        })
    } else {
        None
    };
    let recipient = word_address(Chain::Ethereum, t[1])?;
    let id = u64::try_from(word_u128(&w[0])?).ok()?;
    // The first implementation's `depositETH` records ether as the zero address.
    let token = word_address(Chain::Ethereum, &w[1])?;
    let token = (hex_address(&token) != ZERO).then_some(token);
    Some(BridgeDeposit {
        index,
        protocol: if swap {
            BridgeProtocol::SynapseAndSwap
        } else {
            BridgeProtocol::Synapse
        },
        contract: contract.clone(),
        relay: None,
        depositor: None,
        recipient: hex_address(&recipient),
        token,
        remote_token: None,
        amount: word_u128(&w[2])?,
        fee: DepositFee::default(),
        arrival: None,
        withdrawal: None,
        to_chain: Some(ToChain {
            id,
            contract: None,
            numbering: Default::default(),
        }),
        swap: swap_ask,
        wormhole: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BRIDGE: &str = "0x2796317b0ff8538f253012862c06787adfb8ceb6";

    fn word(v: u128) -> String {
        format!("{v:064x}")
    }

    fn log(topic: &str, data: &[String]) -> Value {
        json!({
            "address": BRIDGE,
            "topics": [topic, format!("0x{}{}", "0".repeat(24), "14d0447f49c8f4c7c6a5bc8b8b2b1cbb1d2ea9d1")],
            "data": format!("0x{}", data.concat()),
        })
    }

    #[test]
    fn a_deposit_and_a_deposit_and_swap() {
        let contract = ct_core::Address::parse(Chain::Ethereum, BRIDGE).unwrap();
        let weth = format!(
            "{}{}",
            "0".repeat(24),
            "c02aaa39b223fe8d0a0e5c4f27ead9083c756cc2"
        );
        let plain = [word(42161), weth.clone(), word(7)];
        let d = token_deposit(&log(SYNAPSE_DEPOSIT, &plain), &contract, 3).unwrap();
        assert_eq!(d.protocol, BridgeProtocol::Synapse);
        assert_eq!(
            (
                d.recipient.as_str(),
                d.amount,
                d.to_chain.as_ref().map(|c| c.id)
            ),
            ("0x14d0447f49c8f4c7c6a5bc8b8b2b1cbb1d2ea9d1", 7, Some(42161))
        );
        assert_eq!(
            d.token.as_ref().map(|t| t.as_str().to_ascii_lowercase()),
            Some("0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2".into())
        );
        assert!(d.depositor.is_none() && d.fee.is_empty());
        let swap = [
            word(42161),
            weth.clone(),
            word(7),
            word(1),
            word(0),
            word(5),
            word(9),
        ];
        let d = token_deposit(&log(SYNAPSE_DEPOSIT_AND_SWAP, &swap), &contract, 3).unwrap();
        assert_eq!(d.protocol, BridgeProtocol::SynapseAndSwap);
        assert_eq!(
            d.swap,
            Some(SwapAsk {
                indexes: Some([1, 0]),
                min_out: "5".into(),
                deadline: "9".into(),
            })
        );
        // A plain deposit asks for no swap; ether is recorded as the zero address.
        let ether = [word(42161), "0".repeat(64), word(7)];
        let d = token_deposit(&log(SYNAPSE_DEPOSIT, &ether), &contract, 3).unwrap();
        assert!(d.token.is_none() && d.swap.is_none());
        // Another layout is not the bridge's record.
        assert!(token_deposit(&log(SYNAPSE_DEPOSIT, &swap), &contract, 3).is_none());
        assert!(token_deposit(&log(SYNAPSE_DEPOSIT_AND_SWAP, &plain), &contract, 3).is_none());
        let mut bad = swap.clone();
        bad[3] = word(256);
        assert!(token_deposit(&log(SYNAPSE_DEPOSIT_AND_SWAP, &bad), &contract, 3).is_none());
    }
}
