//! The verifier's own reading of Synapse's bridge (ADR-0032), apart from the trace's reader
//! (`ct_providers::bridges`): `TokenDeposit` and `TokenDepositAndSwap` written again from their
//! ABI. Both name the recipient, the chain by id, the token and the amount; neither names the
//! depositor; Synapse takes no fee on Ethereum.

use std::collections::{BTreeMap, BTreeSet};

use ct_providers::Result;
use serde_json::{Value, json};

use super::super::facts::{DepositFact, SwapFact};
use super::EthRpc;
use super::bridges::{Log, addr, decimal, hx, is, num, parse, word};

/// keccak256 of `TokenDeposit(address,uint256,address,uint256)`.
const DEPOSIT: &str = "da5273705dbef4bf1b902a131c2eac086b7e1476a8ab0cb4da08af1fe1bd8e3b";
/// keccak256 of
/// `TokenDepositAndSwap(address,uint256,address,uint256,uint8,uint8,uint256,uint256)`.
const DEPOSIT_AND_SWAP: &str = "79c15604b92ef54d3f61f0c40caab8857927ca3d5092367163b4562c1699eb5f";

/// EIP-1967's implementation slot: keccak256("eip1967.proxy.implementation") - 1.
pub(super) const SLOT: &str = "360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";

/// The implementations of Synapse's bridge whose source was checked (Sourcify exact matches):
/// their `deposit` and `depositAndSwap` record and then take the amount from the caller.
const CHECKED: [&str; 7] = [
    "7875af1a6878bda1c129a4e2356a3fd040418be5",
    "1622b32113bd2dfe1d92b30da7fb68b7e5fa81b2",
    "36829ba54e6a0f11fb6e5a45ac5ad2742ec86a0b",
    "64f80a3b1ac0d394d652df0becfbea9db2320782",
    "472822517a019e1eed4533de2d800719057716f1",
    "31fe393815822edacbd81c2262467402199efd0d",
    "5b0000258c622551a1c7c45b9f860ef90200005b",
];

/// A deposit record of Synapse's bridge's layout, whoever emitted it (the label decides).
pub(super) fn one(l: &Log) -> Option<DepositFact> {
    let t = &l.topics;
    let swap = is(t.first()?, DEPOSIT_AND_SWAP);
    if !(swap || is(t.first()?, DEPOSIT)) || t.len() != 2 {
        return None;
    }
    // chainId, token, amount; the swap adds two uint8 token indexes, minDy and a deadline.
    if l.data.len() != if swap { 7 * 32 } else { 3 * 32 } {
        return None;
    }
    let terms = if swap {
        let index = |i| u8::try_from(num(word(&l.data, i)?)?).ok();
        Some(SwapFact {
            indexes: Some([index(3)?, index(4)?]),
            min_out: decimal(word(&l.data, 5)?)?,
            deadline: decimal(word(&l.data, 6)?)?,
        })
    } else {
        None
    };
    // Ether (`depositETH` of the first implementation) is recorded as the zero address.
    let token = addr(word(&l.data, 1)?)?;
    Some(DepositFact {
        index: l.index,
        contract: hx(&l.address),
        relay: None,
        depositor: None,
        recipient: hx(&addr(&t[1])?),
        token: (token != [0; 20]).then(|| hx(&token)),
        remote_token: None,
        amount: num(word(&l.data, 2)?)?,
        fee: None,
        fee_unstated: false,
        refund_to: None,
        withdrawal: None,
        chain_id: Some(u64::try_from(num(word(&l.data, 0)?)?).ok()?),
        chain_contract: None,
        asks_swap: swap,
        swap: terms,
        wormhole_numbering: false,
        wormhole: None,
    })
}

/// The slot's word names one of the checked implementations.
fn checked_implementation(word: &[u8]) -> bool {
    addr(word).is_some_and(|a| CHECKED.contains(&hex::encode(a).as_str()))
}

impl EthRpc {
    /// `deposits` without Synapse's records whose emitter, as an EIP-1967 proxy, did not run a
    /// checked implementation both before `block` and after it, asked of this source's node.
    pub(super) async fn confirm_synapse(
        &self,
        deposits: Vec<DepositFact>,
        logs: &[Value],
        block: u64,
    ) -> Result<Vec<DepositFact>> {
        let synapse: BTreeSet<u32> = logs
            .iter()
            .filter_map(parse)
            .filter(|l| one(l).is_some())
            .map(|l| l.index)
            .collect();
        let mut ran: BTreeMap<String, bool> = BTreeMap::new();
        let mut out = Vec::with_capacity(deposits.len());
        for d in deposits {
            if !synapse.contains(&d.index) {
                out.push(d);
                continue;
            }
            if !ran.contains_key(&d.contract) {
                let mut checked = true;
                for at in [block.saturating_sub(1), block] {
                    let params = json!([d.contract, format!("0x{SLOT}"), format!("0x{at:x}")]);
                    let v = self.rpc("eth_getStorageAt", params).await?;
                    let answer = self.call_result(v, "eth_getStorageAt")?;
                    let word = answer
                        .as_str()
                        .and_then(|s| hex::decode(s.strip_prefix("0x")?).ok())
                        .unwrap_or_default();
                    checked &= checked_implementation(&word);
                }
                ran.insert(d.contract.clone(), checked);
            }
            if ran[&d.contract] {
                out.push(d);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha3::{Digest, Keccak256};

    #[test]
    fn words_as_decimals() {
        let mut w = [0u8; 32];
        assert_eq!(decimal(&w).as_deref(), Some("0"));
        w[31] = 255;
        assert_eq!(decimal(&w).as_deref(), Some("255"));
        w[16..].copy_from_slice(&u128::MAX.to_be_bytes());
        assert_eq!(decimal(&w), Some(u128::MAX.to_string()));
        assert_eq!(
            decimal(&[255; 32]).as_deref(),
            Some("115792089237316195423570985008687907853269984665640564039457584007913129639935")
        );
        assert_eq!(decimal(&[1; 31]), None);
    }

    #[test]
    fn only_a_checked_implementation_counts() {
        let mut w = [0u8; 32];
        assert!(!checked_implementation(&w));
        w[12..].copy_from_slice(&hex::decode(CHECKED[5]).unwrap());
        assert!(checked_implementation(&w));
        w[31] ^= 1;
        assert!(!checked_implementation(&w));
        w[31] ^= 1;
        w[0] = 1;
        assert!(!checked_implementation(&w));
    }

    #[test]
    fn the_slot_is_eip1967s() {
        let mut h: [u8; 32] = Keccak256::digest(b"eip1967.proxy.implementation").into();
        h[31] -= 1;
        assert_eq!(SLOT, hex::encode(h));
    }

    #[test]
    fn sig() {
        let k = |s: &str| hex::encode(Keccak256::digest(s.as_bytes()));
        assert_eq!(DEPOSIT, k("TokenDeposit(address,uint256,address,uint256)"));
        assert_eq!(
            DEPOSIT_AND_SWAP,
            k("TokenDepositAndSwap(address,uint256,address,uint256,uint8,uint8,uint256,uint256)")
        );
    }
}
