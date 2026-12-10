//! The verifier's own reading of Hop's Ethereum bridges (ADR-0031), apart from the trace's
//! reader (`ct_providers::bridges`): the event written again from its ABI, and the token each
//! bridge holds asked of the bridge itself through this source's own node (its immutable
//! `l1CanonicalToken()`; the ether bridge has no such function and reverts), not taken from a
//! table.
//!
//! `TransferSentToL2` names the chain, the recipient, the amount and the relayer's fee; the
//! recipient is to receive the amount less the fee, which is the relayer's. It names no
//! depositor.
//!
//! Hop's CCTP bridge for USDC records `CCTPTransferSent` (chain, recipient, the amount with
//! Hop's fee, the fee): read only with Circle's `DepositForBurn` of the rest in the same
//! receipt (same nonce, by the bridge, for the recipient, into the Circle domain of the
//! chain as Hop's SDK maps them); its token is the bridge's own `nativeToken()`, asked of it,
//! and must be the token Circle burned.

use ct_providers::Result;
use serde_json::json;

use super::super::facts::{DepositFact, SwapFact};
use super::EthRpc;
use super::bridges::{Log, addr, decimal, hx, is, num, word};

/// keccak256 of `TransferSentToL2(uint256,address,uint256,uint256,uint256,address,uint256)`.
const SENT: &str = "0a0607688c86ec1775abcdbab7b33a3a35a6c9cde677c9be880150c231cc6b0b";
/// keccak256 of `l1CanonicalToken()`, first four bytes.
const CANONICAL_TOKEN: &str = "b7a0bda6";

/// Hop's bridges on Ethereum (its SDK's `addresses/mainnet.ts`, hop-protocol/hop commit 3ae90ba):
/// USDC, USDT, MATIC, DAI, ETH, HOP, SNX, sUSD, rETH, MAGIC.
const BRIDGES: [&str; 10] = [
    "3666f603cc164936c1b87e207f36beba4ac5f18a",
    "3e4a3a4796d16c0cd582c382691998f7c06420b6",
    "22b1cbb8d98a01a3b71d034bb899775a76eb1cc2",
    "3d4cc8a61c7528fd86c55cfe061a78dcba48edd1",
    "b8901acb165ed027e32754e0ffe830802919727f",
    "914f986a44acb623a277d6bd17368171fcbe4273",
    "893246facf345c99e4235e5a7bbee7404c988b96",
    "36443fc70e073fe9d50425f82a3ee19fef697d62",
    "87269b23e73305117d0404557badc459ced0dbec",
    "f074540eb83c86211f305e145eb31743e228e57d",
];

/// keccak256 of `CCTPTransferSent(uint64,uint256,address,uint256,uint256)`.
const CCTP_SENT: &str = "10bf4019e09db5876a05d237bfcc676cd84eee2c23f820284906dd7cfa70d2c4";
/// keccak256 of `DepositForBurn(uint64,address,uint256,address,bytes32,uint32,bytes32,bytes32)`.
const DEPOSIT_FOR_BURN: &str = "2fa9ca894982930190727e75500a97d8dc500233a5065e0f3126c48fbe0343c0";
/// keccak256 of `nativeToken()`, first four bytes.
const NATIVE_TOKEN: &str = "e1758bd8";
/// Hop's CCTP bridge on Ethereum (its SDK's `cctpL1Bridge` for USDC).
const CCTP: &str = "7e77461ca2a9d82d26fd5e0da2243bf72ea45747";
/// Circle's TokenMessenger on Ethereum (CCTP v1).
const TOKEN_MESSENGER: &str = "bd3fa81b58ba92a82136038b25adec7066af3155";
/// Circle's domain of each chain Hop's CCTP bridge sends to (Hop's SDK `getCctpDomain.ts`).
const DOMAINS: [(u128, u128); 4] = [(10, 2), (42161, 3), (8453, 6), (137, 7)];

fn listed(a: &[u8; 20]) -> bool {
    BRIDGES.contains(&hex::encode(a).as_str())
}

/// A listed bridge's record, its token not yet asked (see [`EthRpc::hop_tokens`]).
pub(super) fn one(l: &Log) -> Option<DepositFact> {
    let t = &l.topics;
    if !is(t.first()?, SENT) || t.len() != 4 || l.data.len() != 128 || !listed(&l.address) {
        return None;
    }
    let amount = num(word(&l.data, 0)?)?;
    let fee = num(word(&l.data, 3)?)?;
    // amountOutMin and deadline: Hop's bridge there swaps unless both are zero.
    let (min_out, deadline) = (decimal(word(&l.data, 1)?)?, decimal(word(&l.data, 2)?)?);
    let swap = (min_out != "0" || deadline != "0").then_some(SwapFact {
        indexes: None,
        min_out,
        deadline,
    });
    Some(DepositFact {
        index: l.index,
        contract: hx(&l.address),
        relay: None,
        depositor: None,
        recipient: hx(&addr(&t[2])?),
        token: None,
        remote_token: None,
        amount: amount.checked_sub(fee)?,
        fee: (fee > 0).then_some(fee),
        fee_unstated: false,
        refund_to: None,
        withdrawal: None,
        chain_id: Some(u64::try_from(num(&t[1])?).ok()?),
        chain_contract: None,
        asks_swap: false,
        swap,
        wormhole_numbering: false,
        wormhole: None,
    })
}

/// Hop's CCTP record with Circle's burn of it in `all` (exactly one), the token for now the
/// one Circle burned (checked against the bridge's own in [`EthRpc::hop_tokens`]).
pub(super) fn cctp(l: &Log, all: &[Log]) -> Option<DepositFact> {
    let t = &l.topics;
    if !is(t.first()?, CCTP_SENT)
        || t.len() != 4
        || l.data.len() != 64
        || hex::encode(l.address) != CCTP
    {
        return None;
    }
    let chain = num(&t[2])?;
    let recipient = addr(&t[3])?;
    let amount = num(word(&l.data, 0)?)?;
    let fee = num(word(&l.data, 1)?)?;
    let burned = amount.checked_sub(fee).filter(|b| *b > 0)?;
    let domain = DOMAINS.iter().find(|(c, _)| *c == chain)?.1;
    let burns: Vec<[u8; 20]> = all
        .iter()
        .filter(|b| {
            let bt = &b.topics;
            hex::encode(b.address) == TOKEN_MESSENGER
                && bt.len() == 4
                && is(&bt[0], DEPOSIT_FOR_BURN)
                && bt[1] == t[1]
                && addr(&bt[3]).is_some_and(|a| hex::encode(a) == CCTP)
                && b.data.len() == 160
                && word(&b.data, 0).and_then(num) == Some(burned)
                && word(&b.data, 1).and_then(addr) == Some(recipient)
                && word(&b.data, 2).and_then(num) == Some(domain)
        })
        .filter_map(|b| addr(&b.topics[2]))
        .collect();
    let [token] = burns.as_slice() else {
        return None;
    };
    Some(DepositFact {
        index: l.index,
        contract: hx(&l.address),
        relay: None,
        depositor: None,
        recipient: hx(&recipient),
        token: Some(hx(token)),
        remote_token: None,
        amount: burned,
        fee: (fee > 0).then_some(fee),
        fee_unstated: false,
        refund_to: None,
        withdrawal: None,
        chain_id: Some(u64::try_from(chain).ok()?),
        chain_contract: None,
        asks_swap: false,
        swap: None,
        wormhole_numbering: false,
        wormhole: None,
    })
}

impl EthRpc {
    /// Each Hop record with the token its bridge names at `block`: its `l1CanonicalToken()`,
    /// or ether where the call reverts (the ether bridge has none).
    pub(super) async fn hop_tokens(
        &self,
        mut deposits: Vec<DepositFact>,
        block: u64,
    ) -> Result<Vec<DepositFact>> {
        for d in &mut deposits {
            if d.depositor.is_none() && d.contract.strip_prefix("0x") == Some(CCTP) {
                // The CCTP bridge's own token, which Circle must have burned.
                let call = json!({"to": d.contract, "data": format!("0x{NATIVE_TOKEN}")});
                let v = self
                    .rpc("eth_call", json!([call, format!("0x{block:x}")]))
                    .await?;
                let answer = self.call_result(v, "eth_call")?;
                let bytes = answer
                    .as_str()
                    .and_then(|s| hex::decode(s.strip_prefix("0x")?).ok())
                    .unwrap_or_default();
                let own = addr(&bytes).map(|a| hx(&a)).unwrap_or_else(|| hx(&bytes));
                if d.token.as_deref() != Some(own.as_str()) {
                    d.token = Some(format!(
                        "{own} (Circle burned {})",
                        d.token.as_deref().unwrap_or("none")
                    ));
                }
                continue;
            }
            let hop = d.depositor.is_none()
                && d.chain_contract.is_none()
                && d.contract
                    .strip_prefix("0x")
                    .is_some_and(|c| BRIDGES.contains(&c));
            if !hop {
                continue;
            }
            let call = json!({"to": d.contract, "data": format!("0x{CANONICAL_TOKEN}")});
            let v = self
                .rpc("eth_call", json!([call, format!("0x{block:x}")]))
                .await?;
            if v.get("error").is_some_and(|e| e["code"] == 3) {
                continue;
            }
            let answer = self.call_result(v, "eth_call")?;
            let bytes = answer
                .as_str()
                .and_then(|s| hex::decode(s.strip_prefix("0x")?).ok())
                .unwrap_or_default();
            // An answer that is not an address is kept as it came (hex), so that the
            // comparison with the trace's record shows it rather than taking it for ether.
            d.token = Some(addr(&bytes).map(|a| hx(&a)).unwrap_or_else(|| hx(&bytes)));
        }
        Ok(deposits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha3::{Digest, Keccak256};

    #[test]
    fn sig() {
        let k = |s: &str| hex::encode(Keccak256::digest(s.as_bytes()));
        assert_eq!(
            SENT,
            k("TransferSentToL2(uint256,address,uint256,uint256,uint256,address,uint256)")
        );
        assert_eq!(CANONICAL_TOKEN, &k("l1CanonicalToken()")[..8]);
        assert_eq!(
            CCTP_SENT,
            k("CCTPTransferSent(uint64,uint256,address,uint256,uint256)")
        );
        assert_eq!(
            DEPOSIT_FOR_BURN,
            k("DepositForBurn(uint64,address,uint256,address,bytes32,uint32,bytes32,bytes32)")
        );
        assert_eq!(NATIVE_TOKEN, &k("nativeToken()")[..8]);
    }

    fn log(emitter: &str, words: [u128; 4]) -> Log {
        let mut chain = [0u8; 32];
        chain[31] = 100;
        let mut to = [0u8; 32];
        to[12..].copy_from_slice(&[0xaa; 20]);
        Log {
            address: hex::decode(emitter).unwrap().try_into().unwrap(),
            topics: vec![
                hex::decode(SENT).unwrap().try_into().unwrap(),
                chain,
                to,
                [0; 32],
            ],
            data: words
                .iter()
                .flat_map(|w| {
                    let mut b = [0u8; 32];
                    b[16..].copy_from_slice(&w.to_be_bytes());
                    b
                })
                .collect(),
            index: 3,
        }
    }

    #[test]
    fn the_recipient_gets_the_amount_less_the_relayer_fee() {
        let f = one(&log(BRIDGES[3], [1_000, 990, 1, 10])).unwrap();
        assert_eq!((f.amount, f.fee, f.chain_id), (990, Some(10), Some(100)));
        assert_eq!((f.depositor, f.token), (None, None));
        assert_eq!(f.recipient, format!("0x{}", "aa".repeat(20)));
        // Unlisted emitters, fees above the amount and other layouts are not records.
        assert!(one(&log(&"11".repeat(20), [1_000, 0, 0, 0])).is_none());
        assert!(one(&log(BRIDGES[3], [5, 0, 0, 6])).is_none());
        let mut short = log(BRIDGES[3], [5, 0, 0, 0]);
        short.data.truncate(96);
        assert!(one(&short).is_none());
    }
}
