//! The verifier's own reading of ZKsync deposits (ADR-0030), apart from the trace's reader
//! (`ct_providers::bridges`): the same rules, written again from the contracts' ABI, and the
//! chain's contract asked of Ethereum's Bridgehub through this source's own node.
//!
//! - Ether into a chain whose currency is ether: a base-token record (the asset router's, or
//!   the shared bridge's before it) and the one chain request it pairs with (same depositor,
//!   or its alias there; same minted amount), which pairs with no other base-token record.
//!   The request calls nothing and carries value; what it mints beyond is the stated fee.
//! - A request no base-token record pairs with: its contract's record alone (Era before the
//!   shared bridge).
//! - Tokens: the vault's burn with a receiver (the asset of the receipt's logs whose id it is,
//!   or ether's); the shared bridge's deposit before the vault; the legacy bridge's, unless the
//!   vault's burn records the same deposit.

use ct_providers::Result;
use serde_json::json;
use sha3::{Digest, Keccak256};

use super::super::facts::DepositFact;
use super::EthRpc;
use super::bridges::{Log, addr, hx, is, num, word};

/// keccak256 of each event's signature; the tests check them.
const BASE: &str = "0f87e1ea5eb1f034a6071ef630c174063e3d48756f853efaaf4292b929298240";
const BASE_OLD: &str = "249bc8a55d0c4a0034b9aaa6be739bec2d4466e5d859bec9566a8553c405c838";
const REQUEST: &str = "4531cd5795773d7101c17bdeb9f5ab7f47d7056017506f937083be5d6e77a382";
const BURN: &str = "1cd02155ad1064c60598a8bd0e4e795d7e7d0a0f3c38aad04d261f1297fb2545";
const DEPOSIT_OLD: &str = "8768405a01370685449c74c293804d6c9cc216d170acdbdba50b33ed4144447f";
const LEGACY: &str = "dd341179f4edc78148d894d0213a96d212af2cbaf223d19ef6d483bdd47ab81d";
/// How ZKsync's contracts name ether, and the token vault's address on the chains.
const ETHER: [u8; 20] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
const VAULT_THERE: [u8; 20] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 4];
/// Ethereum's Bridgehub.
const BRIDGEHUB: &str = "0x303a465b659cbb0ab36ee643ea362c509eeb5213";

/// The id the vault gives Ethereum token `token`.
fn asset_id(token: &[u8; 20]) -> [u8; 32] {
    let mut b = [0u8; 96];
    b[31] = 1;
    b[44..64].copy_from_slice(&VAULT_THERE);
    b[76..].copy_from_slice(token);
    Keccak256::digest(b).into()
}

fn chain(topic: &[u8; 32]) -> Option<u64> {
    u64::try_from(num(topic)?).ok()
}

struct Base {
    from: [u8; 20],
    chain: u64,
    ether: bool,
    minted: u128,
}

fn base(l: &Log) -> Option<Base> {
    let t = &l.topics;
    if t.len() != 3 || l.data.len() != 64 {
        return None;
    }
    let first = word(&l.data, 0)?;
    let ether = if is(&t[0], BASE) {
        first == asset_id(&ETHER).as_slice()
    } else if is(&t[0], BASE_OLD) {
        addr(first)? == ETHER
    } else {
        return None;
    };
    Some(Base {
        from: addr(&t[2])?,
        chain: chain(&t[1])?,
        ether,
        minted: num(word(&l.data, 1)?)?,
    })
}

struct Request {
    from: [u8; 20],
    to: [u8; 20],
    value: u128,
    minted: u128,
    refund: [u8; 20],
}

fn request(l: &Log) -> Option<Request> {
    if l.topics.len() != 1 || !is(&l.topics[0], REQUEST) {
        return None;
    }
    let d = &l.data;
    let start = usize::try_from(num(word(d, 3)?)?).ok()?;
    let tx = d.get(start..)?;
    // Type 255; value; reserved[0] the minted amount, reserved[1] the refund recipient; the
    // calldata (offset in word 14, from the struct's start) empty.
    if num(word(tx, 0)?)? != 255 {
        return None;
    }
    let calldata = usize::try_from(num(word(tx, 14)?)?).ok()?;
    if num(tx.get(calldata..calldata + 32)?)? != 0 {
        return None;
    }
    let r = Request {
        from: addr(word(tx, 1)?)?,
        to: addr(word(tx, 2)?)?,
        value: num(word(tx, 9)?)?,
        minted: num(word(tx, 10)?)?,
        refund: addr(word(tx, 11)?)?,
    };
    (r.value > 0 && r.minted >= r.value).then_some(r)
}

/// An Ethereum contract's address on the chains: plus 0x1111…1111, modulo 2^160.
fn alias(a: [u8; 20]) -> [u8; 20] {
    let mut out = [0u8; 20];
    let mut carry = 0u16;
    for i in (0..20).rev() {
        let add = if (2..18).contains(&i) { 0 } else { 0x11 };
        let s = u16::from(a[i]) + add + carry;
        out[i] = s as u8;
        carry = s >> 8;
    }
    out
}

fn pairs(b: &Base, r: &Request) -> bool {
    r.minted == b.minted && (r.from == b.from || r.from == alias(b.from))
}

fn fact(l: &Log, depositor: [u8; 20], recipient: [u8; 20], amount: u128) -> DepositFact {
    DepositFact {
        index: l.index,
        contract: hx(&l.address),
        relay: None,
        depositor: Some(hx(&depositor)),
        recipient: hx(&recipient),
        token: None,
        remote_token: None,
        amount,
        fee: None,
        fee_unstated: false,
        refund_to: None,
        withdrawal: None,
        chain_id: None,
        chain_contract: None,
        asks_swap: false,
        swap: None,
        wormhole_numbering: false,
        wormhole: None,
    }
}

fn with_request_fee(mut f: DepositFact, r: &Request) -> DepositFact {
    if r.minted > r.value {
        f.fee = Some(r.minted - r.value);
        f.refund_to = Some(hx(&r.refund));
    }
    f
}

fn burn(l: &Log, all: &[Log]) -> Option<DepositFact> {
    let t = &l.topics;
    if t.len() != 4 || !is(&t[0], BURN) || l.data.len() != 64 {
        return None;
    }
    let receiver = addr(word(&l.data, 0)?)?;
    let amount = num(word(&l.data, 1)?)?;
    if receiver == [0; 20] || amount == 0 {
        return None;
    }
    let token = if t[2] == asset_id(&ETHER) {
        None
    } else {
        Some(
            all.iter()
                .map(|m| m.address)
                .find(|a| asset_id(a) == t[2])?,
        )
    };
    let mut f = fact(l, addr(&t[3])?, receiver, amount);
    f.token = token.map(|a| hx(&a));
    f.chain_id = Some(chain(&t[1])?);
    Some(f)
}

/// The ZKsync deposit `l` records, if any.
pub(super) fn one(l: &Log, all: &[Log]) -> Option<DepositFact> {
    let t = &l.topics;
    let sig = t.first()?;
    if let Some(b) = base(l) {
        if !b.ether {
            return None;
        }
        let mut found = all.iter().filter_map(|m| Some((m, request(m)?)));
        let (m, r) = found.by_ref().find(|(_, r)| pairs(&b, r))?;
        if found.any(|(_, x)| pairs(&b, &x)) {
            return None;
        }
        if all.iter().filter_map(base).filter(|x| pairs(x, &r)).count() != 1 {
            return None;
        }
        let mut f = with_request_fee(fact(l, b.from, r.to, r.value), &r);
        f.chain_id = Some(b.chain);
        f.chain_contract = Some(hx(&m.address));
        return Some(f);
    }
    if let Some(r) = request(l) {
        if all.iter().filter_map(base).any(|b| pairs(&b, &r)) {
            return None;
        }
        return Some(with_request_fee(fact(l, r.from, r.to, r.value), &r));
    }
    if is(sig, BURN) {
        return burn(l, all);
    }
    if is(sig, DEPOSIT_OLD) && t.len() == 4 && l.data.len() == 96 {
        let amount = num(word(&l.data, 2)?)?;
        let token = addr(word(&l.data, 1)?)?;
        if amount == 0 {
            return None;
        }
        let mut f = fact(l, addr(&t[3])?, addr(word(&l.data, 0)?)?, amount);
        f.token = (token != ETHER).then(|| hx(&token));
        f.chain_id = Some(chain(&t[1])?);
        return Some(f);
    }
    if is(sig, LEGACY) && t.len() == 4 && l.data.len() == 64 {
        let amount = num(word(&l.data, 1)?)?;
        if amount == 0 {
            return None;
        }
        let mut f = fact(l, addr(&t[2])?, addr(&t[3])?, amount);
        f.token = Some(hx(&addr(word(&l.data, 0)?)?));
        let burnt = all.iter().filter_map(|m| burn(m, all)).any(|b| {
            (&b.depositor, &b.recipient, &b.token, b.amount)
                == (&f.depositor, &f.recipient, &f.token, f.amount)
        });
        return (!burnt).then_some(f);
    }
    None
}

impl EthRpc {
    /// `deposits` without the ZKsync records whose chain contract Ethereum's Bridgehub does
    /// not name for their chain id at `block`, asked of this source's node: `getZKChain`, or
    /// `getHyperchain` where that reverts (before 2025).
    pub(super) async fn confirm_zk_chains(
        &self,
        deposits: Vec<DepositFact>,
        block: u64,
    ) -> Result<Vec<DepositFact>> {
        let mut out = Vec::with_capacity(deposits.len());
        for d in deposits {
            let (Some(id), Some(contract)) = (d.chain_id, d.chain_contract.as_deref()) else {
                out.push(d);
                continue;
            };
            if self.zk_chain(id, block).await?.as_deref() == Some(contract) {
                out.push(d);
            }
        }
        Ok(out)
    }

    async fn zk_chain(&self, id: u64, block: u64) -> Result<Option<String>> {
        for name in ["getZKChain(uint256)", "getHyperchain(uint256)"] {
            let selector = hex::encode(&Keccak256::digest(name.as_bytes())[..4]);
            let call = json!({"to": BRIDGEHUB, "data": format!("0x{selector}{id:064x}")});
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
            if bytes.is_empty() {
                continue;
            }
            return Ok(addr(&bytes).filter(|a| *a != [0; 20]).map(|a| hx(&a)));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sig() {
        let k = |s: &str| hex::encode(Keccak256::digest(s.as_bytes()));
        assert_eq!(
            BASE,
            k("BridgehubDepositBaseTokenInitiated(uint256,address,bytes32,uint256)")
        );
        assert_eq!(
            BASE_OLD,
            k("BridgehubDepositBaseTokenInitiated(uint256,address,address,uint256)")
        );
        assert_eq!(
            REQUEST,
            k(
                "NewPriorityRequest(uint256,bytes32,uint64,(uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256[4],bytes,bytes,uint256[],bytes,bytes),bytes[])"
            )
        );
        assert_eq!(
            BURN,
            k("BridgeBurn(uint256,bytes32,address,address,uint256)")
        );
        assert_eq!(
            DEPOSIT_OLD,
            k("BridgehubDepositInitiated(uint256,bytes32,address,address,address,uint256)")
        );
        assert_eq!(
            LEGACY,
            k("DepositInitiated(bytes32,address,address,address,uint256)")
        );
        // Ether's asset id, as the vault's records on chain give it.
        assert_eq!(
            hex::encode(asset_id(&ETHER)),
            "05e1c3ae4b9732444ae25217ac7666e46fa365fee1768de00c9fcb65532b7609"
        );
    }

    #[test]
    fn alias_adds_the_offset() {
        let mut a = [0u8; 20];
        a[19] = 0xff;
        let out = alias(a);
        assert_eq!(hex::encode(out), "1111000000000000000000000000000000001210");
        // The asset router's alias, as its requests name it on the chains.
        let router: [u8; 20] = hex::decode("8829ad80e425c646dab305381ff105169feece56")
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(
            hex::encode(alias(router)),
            "993aad80e425c646dab305381ff105169feedf67"
        );
    }
}
