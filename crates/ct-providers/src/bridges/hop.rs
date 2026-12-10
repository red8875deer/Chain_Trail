//! Hop's Ethereum bridges (ADR-0031): `TransferSentToL2` of an L1 bridge, which names the
//! chain by id, the recipient, the amount and the relayer's fee, but not the depositor.
//!
//! The event does not name the token either: each L1 bridge holds one, its
//! `l1CanonicalToken` (ether for the ether bridge), so only the bridges listed here are read.
//! The list is Hop's own SDK's (`packages/sdk/src/addresses/mainnet.ts` of hop-protocol/hop,
//! MIT, commit 3ae90ba); each ERC-20 bridge's `l1CanonicalToken()` returned the token listed
//! for it on Ethereum (an immutable), and the verifier asks it again for every deposit.
//!
//! What the bridge does (hop-protocol/contracts, branch `v1`, commit 5d1140f, the deployed
//! layout): `sendToL2` takes `amount` from the caller (an ERC-20 `transferFrom` of the caller,
//! or the call's value for ether) and sends the other chain a message; there the relayer is
//! minted `relayerFee` and the recipient `amount - relayerFee` of Hop's h-token, swapped in
//! Hop's AMM for the chain's token when the deposit sets a minimum or deadline.
//!
//! Hop's CCTP bridge for USDC (`L1_HopCCTPImplementation`, its verified source on Sourcify,
//! an exact match) records `CCTPTransferSent`: `send` takes `amount` of its immutable
//! `nativeToken` from the caller, pays `bonderFee` of it to Hop's fee collector and burns the
//! rest through Circle's TokenMessenger (`depositForBurn`) for the recipient on the chain
//! Circle's domain names. The record is read only with that burn in the same receipt: Circle's
//! `DepositForBurn` by the same nonce, of the rest, for the recipient, into the domain Hop's
//! SDK gives the record's chain.

use ct_core::{
    Address, BridgeDeposit, BridgeProtocol, Chain, DepositFee, SwapAsk, ToChain, word_decimal,
};
use serde_json::Value;

use super::{hex_address, topics, word_u128, words};
use crate::evm::word_address;

/// `TransferSentToL2(uint256 indexed chainId, address indexed recipient, uint256 amount,
/// uint256 amountOutMin, uint256 deadline, address indexed relayer, uint256 relayerFee)`.
pub(crate) const HOP_SENT_TO_L2: &str =
    "0x0a0607688c86ec1775abcdbab7b33a3a35a6c9cde677c9be880150c231cc6b0b";

/// Hop's L1 bridges and the token each holds (`None`: ether), lowercase.
pub(crate) const HOP_L1_BRIDGES: [(&str, Option<&str>); 10] = [
    (
        "0x3666f603cc164936c1b87e207f36beba4ac5f18a",
        Some("0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"),
    ),
    (
        "0x3e4a3a4796d16c0cd582c382691998f7c06420b6",
        Some("0xdac17f958d2ee523a2206206994597c13d831ec7"),
    ),
    (
        "0x22b1cbb8d98a01a3b71d034bb899775a76eb1cc2",
        Some("0x7d1afa7b718fb893db30a3abc0cfc608aacfebb0"),
    ),
    (
        "0x3d4cc8a61c7528fd86c55cfe061a78dcba48edd1",
        Some("0x6b175474e89094c44da98b954eedeac495271d0f"),
    ),
    ("0xb8901acb165ed027e32754e0ffe830802919727f", None),
    (
        "0x914f986a44acb623a277d6bd17368171fcbe4273",
        Some("0xc5102fe9359fd9a28f877a67e36b0f050d81a3cc"),
    ),
    (
        "0x893246facf345c99e4235e5a7bbee7404c988b96",
        Some("0xc011a73ee8576fb46f5e1c5751ca3b9fe0af2a6f"),
    ),
    (
        "0x36443fc70e073fe9d50425f82a3ee19fef697d62",
        Some("0x57ab1ec28d129707052df4df418d58a2d46d5f51"),
    ),
    (
        "0x87269b23e73305117d0404557badc459ced0dbec",
        Some("0xae78736cd615f374d3085123a210448e74fc6393"),
    ),
    (
        "0xf074540eb83c86211f305e145eb31743e228e57d",
        Some("0xb0c7a3ba49c7a6eaba6cd4a96c55a1391070ac9a"),
    ),
];

/// `CCTPTransferSent(uint64 indexed cctpNonce, uint256 indexed chainId, address indexed
/// recipient, uint256 amount, uint256 bonderFee)`.
pub(crate) const HOP_CCTP_SENT: &str =
    "0x10bf4019e09db5876a05d237bfcc676cd84eee2c23f820284906dd7cfa70d2c4";

/// Hop's CCTP bridge on Ethereum and its token, USDC (Hop's SDK: `cctpL1Bridge` and
/// `l1CanonicalToken` of USDC on Ethereum; the bridge's `nativeToken()` answers the same),
/// lowercase.
pub(crate) const HOP_CCTP: (&str, &str) = (
    "0x7e77461ca2a9d82d26fd5e0da2243bf72ea45747",
    "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48",
);

/// Circle's TokenMessenger on Ethereum (CCTP v1; Hop's node configuration names it), whose
/// `DepositForBurn(uint64 indexed nonce, address indexed burnToken, uint256 amount, address
/// indexed depositor, bytes32 mintRecipient, uint32 destinationDomain, bytes32
/// destinationTokenMessenger, bytes32 destinationCaller)` burns the deposit.
const TOKEN_MESSENGER: &str = "0xbd3fa81b58ba92a82136038b25adec7066af3155";
pub(crate) const DEPOSIT_FOR_BURN: &str =
    "0x2fa9ca894982930190727e75500a97d8dc500233a5065e0f3126c48fbe0343c0";

/// Circle's domain of each chain Hop's CCTP bridge sends to, as Hop's SDK maps them
/// (`packages/sdk/src/utils/getCctpDomain.ts`, commit 3ae90ba): OP Mainnet, Arbitrum One,
/// Base, Polygon.
const HOP_CCTP_DOMAINS: [(u64, u128); 4] = [(10, 2), (42161, 3), (8453, 6), (137, 7)];

/// The deposit Hop's CCTP bridge records with `CCTPTransferSent`: to the recipient, the amount
/// less Hop's fee (what Circle burns for it); the fee stated; the chain by id. Only with
/// Circle's burn of it in the receipt (exactly one), else not read. No depositor: neither
/// event names the caller (Circle's names Hop's bridge).
pub(super) fn cctp_sent(
    l: &Value,
    contract: &Address,
    index: u32,
    all: &[&Value],
) -> Option<BridgeDeposit> {
    let t = topics(l);
    let w = words(l)?;
    // cctpNonce, chainId and recipient are indexed; amount (with the fee) and bonderFee.
    if t.len() != 4 || w.len() != 2 || hex_address(contract) != HOP_CCTP.0 {
        return None;
    }
    let id = u64::try_from(word_u128(t[2])?).ok()?;
    let recipient = word_address(Chain::Ethereum, t[3])?;
    let (amount, fee) = (word_u128(&w[0])?, word_u128(&w[1])?);
    let burned = amount.checked_sub(fee).filter(|b| *b > 0)?;
    let domain = HOP_CCTP_DOMAINS.iter().find(|(c, _)| *c == id)?.1;
    let burn = |b: &Value| {
        let bt = topics(b);
        let Some(bw) = words(b) else {
            return false;
        };
        let at = |w: &str, a: &str| {
            word_address(Chain::Ethereum, w).is_some_and(|x| hex_address(&x) == a)
        };
        b["address"]
            .as_str()
            .is_some_and(|a| a.eq_ignore_ascii_case(TOKEN_MESSENGER))
            && bt.len() == 4
            && bt[0].eq_ignore_ascii_case(DEPOSIT_FOR_BURN)
            && bt[1].eq_ignore_ascii_case(t[1])
            && at(bt[2], HOP_CCTP.1)
            && at(bt[3], HOP_CCTP.0)
            // amount, mintRecipient, destinationDomain, destinationTokenMessenger, caller
            && bw.len() == 5
            && word_u128(&bw[0]) == Some(burned)
            && word_address(Chain::Ethereum, &bw[1]).as_ref() == Some(&recipient)
            && word_u128(&bw[2]) == Some(domain)
    };
    if all.iter().filter(|b| burn(b)).count() != 1 {
        return None;
    }
    Some(BridgeDeposit {
        index,
        protocol: BridgeProtocol::HopCctp,
        contract: contract.clone(),
        relay: None,
        depositor: None,
        recipient: hex_address(&recipient),
        token: Some(Address::parse(Chain::Ethereum, HOP_CCTP.1).ok()?),
        remote_token: None,
        amount: burned,
        fee: DepositFee {
            stated: (fee > 0).then_some(fee),
            ..DepositFee::default()
        },
        arrival: None,
        withdrawal: None,
        to_chain: Some(ToChain {
            id,
            contract: None,
            numbering: Default::default(),
        }),
        swap: None,
        wormhole: None,
    })
}

/// The deposit a listed bridge's `TransferSentToL2` records: to the recipient, the amount less
/// the relayer's fee; the fee stated; the chain by id. No depositor: the event names none.
pub(super) fn sent_to_l2(l: &Value, contract: &Address, index: u32) -> Option<BridgeDeposit> {
    let t = topics(l);
    let w = words(l)?;
    // chainId, recipient and relayer are indexed; amount, amountOutMin, deadline, relayerFee.
    if t.len() != 4 || w.len() != 4 {
        return None;
    }
    let (_, token) = HOP_L1_BRIDGES
        .iter()
        .find(|(b, _)| *b == hex_address(contract))?;
    let token = match token {
        Some(t) => Some(Address::parse(Chain::Ethereum, t).ok()?),
        None => None,
    };
    let id = u64::try_from(word_u128(t[1])?).ok()?;
    let recipient = word_address(Chain::Ethereum, t[2])?;
    let (amount, fee) = (word_u128(&w[0])?, word_u128(&w[3])?);
    // Hop's L2 bridge swaps the h-token in its AMM unless both are zero (`_distribute`).
    let (min_out, deadline) = (word_decimal(&w[1])?, word_decimal(&w[2])?);
    let swap = (min_out != "0" || deadline != "0").then_some(SwapAsk {
        indexes: None,
        min_out,
        deadline,
    });
    Some(BridgeDeposit {
        index,
        protocol: BridgeProtocol::Hop,
        contract: contract.clone(),
        relay: None,
        depositor: None,
        recipient: hex_address(&recipient),
        token,
        remote_token: None,
        amount: amount.checked_sub(fee)?,
        fee: DepositFee {
            stated: (fee > 0).then_some(fee),
            ..DepositFee::default()
        },
        arrival: None,
        withdrawal: None,
        to_chain: Some(ToChain {
            id,
            contract: None,
            numbering: Default::default(),
        }),
        swap,
        wormhole: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ETH_BRIDGE: &str = "0xb8901acb165ed027e32754e0ffe830802919727f";
    const DAI_BRIDGE: &str = "0x3d4cc8a61c7528fd86c55cfe061a78dcba48edd1";

    fn word(v: u128) -> String {
        format!("{v:064x}")
    }

    fn log(emitter: &str, chain: u64, amount: u128, fee: u128) -> Value {
        json!({
            "address": emitter,
            "logIndex": "0x7",
            "topics": [
                HOP_SENT_TO_L2,
                format!("0x{}", word(chain.into())),
                "0x000000000000000000000000824b61d425105bc76311ccdf9d1f323d8ad027d0",
                "0x000000000000000000000000710bda329b2a6224e4b44833de30f38e7f81d564",
            ],
            "data": format!("0x{}{}{}{}", word(amount), word(0), word(0), word(fee)),
        })
    }

    fn read(l: &Value) -> Option<BridgeDeposit> {
        let c = Address::parse(Chain::Ethereum, l["address"].as_str().unwrap()).unwrap();
        sent_to_l2(l, &c, 7)
    }

    #[test]
    fn the_relayer_fee_comes_out_of_the_amount() {
        let d = read(&log(DAI_BRIDGE, 100, 1_000, 10)).unwrap();
        assert_eq!(d.amount, 990);
        assert_eq!(d.fee.stated, Some(10));
        assert!(d.fee.covers(d.amount, 1_000));
        assert_eq!(d.depositor, None);
        assert_eq!(
            d.token.unwrap().as_str(),
            "0x6b175474e89094c44da98b954eedeac495271d0f"
        );
        assert_eq!(
            d.to_chain,
            Some(ToChain {
                id: 100,
                contract: None,
                numbering: Default::default(),
            })
        );
        assert_eq!(d.recipient, "0x824b61d425105bc76311ccdf9d1f323d8ad027d0");
        // No fee: none stated.
        let d = read(&log(ETH_BRIDGE, 42170, 1_000, 0)).unwrap();
        assert_eq!(
            (d.amount, d.token, d.fee),
            (1_000, None, DepositFee::default())
        );
    }

    #[test]
    fn a_minimum_or_a_deadline_asks_for_a_swap() {
        // Neither: the recipient is minted the h-token.
        assert_eq!(read(&log(DAI_BRIDGE, 10, 5, 0)).unwrap().swap, None);
        for (min, deadline) in [(4, 0), (0, 9), (4, 9)] {
            let mut l = log(DAI_BRIDGE, 10, 5, 0);
            l["data"] = json!(format!(
                "0x{}{}{}{}",
                word(5),
                word(min),
                word(deadline),
                word(0)
            ));
            assert_eq!(
                read(&l).unwrap().swap,
                Some(SwapAsk {
                    indexes: None,
                    min_out: min.to_string(),
                    deadline: deadline.to_string(),
                })
            );
        }
    }

    #[test]
    fn only_listed_bridges_with_the_whole_layout_are_read() {
        // The token is the bridge's: an unlisted emitter's is not known.
        assert!(read(&log("0x0000000000000000000000000000000000000001", 10, 5, 0)).is_none());
        // A fee above the amount, a chain id beyond 64 bits, a shorter layout.
        assert!(read(&log(DAI_BRIDGE, 10, 5, 6)).is_none());
        let mut big = log(DAI_BRIDGE, 10, 5, 0);
        big["topics"][1] = json!(format!("0x{}", "1".repeat(64)));
        assert!(read(&big).is_none());
        let mut short = log(DAI_BRIDGE, 10, 5, 0);
        short["data"] = json!(format!("0x{}{}{}", word(5), word(0), word(0)));
        assert!(read(&short).is_none());
        let mut three = log(DAI_BRIDGE, 10, 5, 0);
        three["topics"].as_array_mut().unwrap().pop();
        assert!(read(&three).is_none());
    }
}
