//! Ethereum parsing shared by the Ethereum reader: hex numbers, addresses in log topics, ERC-20 `Transfer` logs and WETH9 `Deposit`/`Withdrawal` logs (ADR-0021), fees.

use ct_core::{Address, Asset, Chain};
use serde_json::Value;

/// ERC-20 `Transfer(address,address,uint256)`.
pub(crate) const TRANSFER_TOPIC: &str =
    "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
/// The canonical wrapped-ether contract (WETH9) on Ethereum mainnet.
pub const WETH: &str = "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2";
/// WETH9 `Deposit(address indexed dst, uint wad)`.
pub(crate) const DEPOSIT_TOPIC: &str =
    "0xe1fffcc4923d04b559f4d29a8bfc6cda04eb5b0d3c460751c2402c5c5cc9109c";
/// WETH9 `Withdrawal(address indexed src, uint wad)`.
pub(crate) const WITHDRAWAL_TOPIC: &str =
    "0x7fcf532c15f0a6db0bd6d0e038bea71d30d808c7d98cb3bf7268a95bf5081b65";
/// The code of an EIP-7702 delegation starts with this: an ordinary account (it has a private
/// key) that runs a contract's code, followed like any account.
pub(crate) const DELEGATION_PREFIX: &str = "0xef0100";
/// Every transaction uses at least this much gas: a receipt saying less has an unknown fee.
pub(crate) const MIN_TX_GAS: u128 = 21_000;
/// The Byzantium upgrade: receipts from here on say whether the transaction succeeded.
pub const BYZANTIUM_BLOCK: u64 = 4_370_000;

pub(crate) fn hex_u64(v: &Value) -> Option<u64> {
    let s = v.as_str()?.strip_prefix("0x")?;
    if s.is_empty() {
        return None;
    }
    u64::from_str_radix(s, 16).ok()
}

pub(crate) fn hex_u128(v: &Value) -> Option<u128> {
    hex_str_u128(v.as_str()?)
}

/// A `0x` hex number of at most 128 bits (leading zeros allowed).
pub(crate) fn hex_str_u128(s: &str) -> Option<u128> {
    let s = s.strip_prefix("0x")?;
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let s = s.trim_start_matches('0');
    if s.is_empty() {
        return Some(0);
    }
    if s.len() > 32 {
        return None;
    }
    u128::from_str_radix(s, 16).ok()
}

/// The address (on `chain`) in the last 20 bytes of a 32-byte topic word.
pub(crate) fn word_address(chain: Chain, word: &str) -> Option<Address> {
    let w = word.strip_prefix("0x")?;
    if w.len() != 64 || !w[..24].bytes().all(|b| b == b'0') {
        return None;
    }
    Address::parse(chain, &format!("0x{}", &w[24..])).ok()
}

/// The chain's WETH9-like contract (ADR-0021), if it has one (`network::Network::weth9`).
pub(crate) fn weth9(chain: Chain) -> Option<Address> {
    let w = crate::network::Network::of(chain)?.weth9?;
    Some(Address::parse(chain, w).expect("valid address"))
}

/// Whether `a` is the chain's WETH9-like contract.
pub(crate) fn is_weth(a: &Address) -> bool {
    weth9(a.chain()).is_some_and(|w| &w == a)
}

/// The WETH asset of a WETH9-like contract (symbol `WETH`, 18 decimals), named alike
/// wherever it is read.
pub(crate) fn weth_asset(weth: &Address) -> Asset {
    Asset::token(weth.chain(), weth.clone(), "WETH", 18)
}

fn topics(log: &Value) -> Option<Vec<&str>> {
    Some(
        log["topics"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .collect(),
    )
}

/// A 32-byte data word as an amount (`None` beyond 128 bits or not one word).
fn data_amount(log: &Value) -> Option<u128> {
    let data = log["data"].as_str().filter(|d| d.len() == 66)?;
    hex_str_u128(data)
}

/// What a WETH `Deposit` or `Withdrawal` log moves (ADR-0021): `Deposit(dst, wad)` is `wad`
/// WETH from the contract to `dst`, `Withdrawal(src, wad)` is `wad` WETH from `src` to the
/// contract; `None` for any other log (another contract's event of the same signature
/// included).
pub(crate) fn wrap_move(chain: Chain, log: &Value) -> Option<(Address, Address, u128)> {
    let weth = weth9(chain)?;
    let contract = log["address"].as_str()?;
    if !contract.eq_ignore_ascii_case(weth.as_str()) || log["removed"].as_bool() == Some(true) {
        return None;
    }
    let amount = data_amount(log)?;
    match topics(log)?.as_slice() {
        [t, dst] if t.eq_ignore_ascii_case(DEPOSIT_TOPIC) => {
            Some((weth, word_address(chain, dst)?, amount))
        }
        [t, src] if t.eq_ignore_ascii_case(WITHDRAWAL_TOPIC) => {
            Some((word_address(chain, src)?, weth, amount))
        }
        _ => None,
    }
}

/// What an ERC-20 `Transfer` log moves: (token, from, to, amount). ERC-721 transfers (four
/// topics) and removed logs are not; an amount beyond 128 bits is `Err` (likely spam).
pub(crate) fn transfer_log(
    chain: Chain,
    log: &Value,
) -> Option<Result<(Address, Address, Address, u128), ()>> {
    if log["removed"].as_bool() == Some(true) {
        return None;
    }
    let t = topics(log)?;
    if t.len() != 3 || !t[0].eq_ignore_ascii_case(TRANSFER_TOPIC) {
        return None;
    }
    let parsed = (|| {
        let token = Address::parse(chain, log["address"].as_str()?).ok()?;
        Some((
            token,
            word_address(chain, t[1])?,
            word_address(chain, t[2])?,
            data_amount(log)?,
        ))
    })();
    Some(parsed.ok_or(()))
}

/// The fee a receipt shows: gas used × the price paid (the receipt's effective price, else
/// `tx_price`), plus the blob fee of a blob transaction (EIP-4844); on OP Stack chains plus
/// the L1 data fee (`l1Fee`). Transactions that come from Ethereum pay none (OP Stack
/// deposits, type `0x7e`; Arbitrum ether deposits, type `0x64`). `Err` names what is missing
/// or wrong, or a fee this reader cannot work out (an operator fee, an Arbitrum retryable).
pub(crate) fn receipt_fee(
    chain: Chain,
    receipt: &Value,
    tx_price: Option<u128>,
) -> Result<u128, String> {
    let kind = receipt["type"].as_str().unwrap_or("0x0");
    match (chain, kind) {
        (Chain::Optimism | Chain::Base, OP_DEPOSIT_TYPE) | (Chain::Arbitrum, ARB_DEPOSIT_TYPE) => {
            return Ok(0);
        }
        (Chain::Arbitrum, k) if ARB_SYSTEM_TYPES.contains(&k) => {
            return Err(format!(
                "an Arbitrum system transaction (type {k}): its fee is paid from what came with it, not read here"
            ));
        }
        _ => {}
    }
    let l1 = if chain.is_op_stack() {
        for f in ["operatorFeeScalar", "operatorFeeConstant"] {
            if hex_u128(&receipt[f]).is_some_and(|v| v > 0) {
                return Err(format!("an operator fee ({f} {}) is not read", receipt[f]));
            }
        }
        match &receipt["l1Fee"] {
            Value::Null => 0,
            v => hex_u128(v).ok_or_else(|| format!("L1 fee {v}"))?,
        }
    } else {
        0
    };
    let gas_used =
        hex_u128(&receipt["gasUsed"]).ok_or_else(|| format!("gas used {}", receipt["gasUsed"]))?;
    if gas_used < MIN_TX_GAS {
        return Err(format!(
            "gas used {gas_used} (every transaction uses at least {MIN_TX_GAS}): the fee is unknown"
        ));
    }
    let price = hex_u128(&receipt["effectiveGasPrice"])
        .or(tx_price)
        .ok_or("no gas price")?;
    let blob = match (
        hex_u128(&receipt["blobGasUsed"]),
        hex_u128(&receipt["blobGasPrice"]),
    ) {
        (Some(u), Some(p)) => u.checked_mul(p),
        _ => Some(0),
    };
    gas_used
        .checked_mul(price)
        .zip(blob)
        .and_then(|(a, b)| a.checked_add(b))
        .and_then(|a| a.checked_add(l1))
        .ok_or_else(|| "the fee overflows".to_string())
}

/// OP Stack deposit transaction (from Ethereum through the portal).
pub(crate) const OP_DEPOSIT_TYPE: &str = "0x7e";
/// Arbitrum ether deposit (from Ethereum through the delayed inbox).
pub(crate) const ARB_DEPOSIT_TYPE: &str = "0x64";
/// Arbitrum's other system transaction types: unsigned, contract, retry, submit retryable,
/// internal.
const ARB_SYSTEM_TYPES: [&str; 5] = ["0x65", "0x66", "0x68", "0x69", "0x6a"];

/// A token asset from its symbol and decimals (`?` for an empty symbol), on the contract's
/// chain.
pub(crate) fn token_asset(contract: &Address, symbol: &str, decimals: u8) -> Asset {
    let symbol = if symbol.trim().is_empty() {
        "?"
    } else {
        symbol.trim()
    };
    Asset::token(contract.chain(), contract.clone(), symbol, decimals)
}

/// Unix seconds of an ISO 8601 UTC time such as `2019-09-25T23:30:45.000Z`.
pub(crate) fn iso_utc_seconds(s: &str) -> Option<u64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.splitn(3, '-');
    let (y, m, day): (i64, i64, i64) = (
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
    );
    let time = time.split('.').next()?;
    let mut t = time.splitn(3, ':');
    let (h, mi, se): (i64, i64, i64) = (
        t.next()?.parse().ok()?,
        t.next()?.parse().ok()?,
        t.next()?.parse().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3_600 + mi * 60 + se).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topic_words_are_addresses() {
        let w = "0x0000000000000000000000005e903981f9c8fce6c2c48214e3c8056de91c291b";
        let a = word_address(Chain::Ethereum, w).unwrap();
        assert_eq!(a.as_str(), "0x5e903981f9c8fce6c2c48214e3c8056de91c291b");
        assert!(word_address(Chain::Ethereum, "0x01").is_none());
    }

    #[test]
    fn hex_numbers() {
        assert_eq!(hex_str_u128("0x0"), Some(0));
        assert_eq!(hex_str_u128("0x000a"), Some(10));
        assert_eq!(hex_str_u128(&format!("0x{}", "f".repeat(33))), None);
        assert_eq!(hex_str_u128("0x"), None);
        assert_eq!(hex_str_u128("12"), None);
        assert_eq!(hex_u64(&Value::String("0x838c0e".into())), Some(8_621_070));
    }

    #[test]
    fn iso_times() {
        // Block 8,621,070's time.
        assert_eq!(
            iso_utc_seconds("2019-09-25T23:30:45.000Z"),
            Some(1_569_454_245)
        );
        assert_eq!(iso_utc_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            iso_utc_seconds("2024-02-29T12:00:00.000Z"),
            Some(1_709_208_000)
        );
        assert_eq!(iso_utc_seconds("2024-13-01T00:00:00Z"), None);
        assert_eq!(iso_utc_seconds("2024-01-01 00:00:00"), None);
    }

    fn log(topics: &[&str], data: &str) -> Value {
        serde_json::json!({"address": WETH, "topics": topics, "data": data})
    }

    fn weth() -> Address {
        weth9(Chain::Ethereum).unwrap()
    }

    #[test]
    fn deposits_come_from_the_contract_and_withdrawals_go_to_it() {
        let who = "0x0000000000000000000000006462149ea1322246a0a0d92cadcea01b36fb30f9";
        let wad = "0x000000000000000000000000000000000000000000000000039bb49f599a0000";
        let me = Address::parse(
            Chain::Ethereum,
            "0x6462149ea1322246a0a0d92cadcea01b36fb30f9",
        )
        .unwrap();
        let d = wrap_move(Chain::Ethereum, &log(&[DEPOSIT_TOPIC, who], wad)).unwrap();
        assert_eq!(d, (weth(), me.clone(), 260_000_000_000_000_000));
        let w = wrap_move(Chain::Ethereum, &log(&[WITHDRAWAL_TOPIC, who], wad)).unwrap();
        assert_eq!(w, (me.clone(), weth(), 260_000_000_000_000_000));
        let mut other = log(&[DEPOSIT_TOPIC, who], wad);
        other["address"] = "0xdac17f958d2ee523a2206206994597c13d831ec7".into();
        assert!(wrap_move(Chain::Ethereum, &other).is_none());
        let t = log(&[TRANSFER_TOPIC, who, who], wad);
        assert!(wrap_move(Chain::Ethereum, &t).is_none());
        assert_eq!(
            transfer_log(Chain::Ethereum, &t),
            Some(Ok((weth(), me.clone(), me, 260_000_000_000_000_000)))
        );
    }

    #[test]
    fn fees_from_receipts() {
        let r = serde_json::json!({"gasUsed": "0x5208", "effectiveGasPrice": "0x3b9aca00"});
        assert_eq!(
            receipt_fee(Chain::Ethereum, &r, None),
            Ok(21_000 * 1_000_000_000)
        );
        let old = serde_json::json!({"gasUsed": "0x5208"});
        assert_eq!(receipt_fee(Chain::Ethereum, &old, Some(2)), Ok(42_000));
        assert!(receipt_fee(Chain::Ethereum, &old, None).is_err());
        let blob = serde_json::json!({"gasUsed": "0x5208", "effectiveGasPrice": "0x1",
            "blobGasUsed": "0x20000", "blobGasPrice": "0x2"});
        assert_eq!(
            receipt_fee(Chain::Ethereum, &blob, None),
            Ok(21_000 + 0x40000)
        );
        let low = serde_json::json!({"gasUsed": "0x1", "effectiveGasPrice": "0x1"});
        assert!(receipt_fee(Chain::Ethereum, &low, None).is_err());
        // OP Stack: the L1 data fee too; deposits pay nothing.
        let op = serde_json::json!({"type": "0x2", "gasUsed": "0x5208",
            "effectiveGasPrice": "0x18815", "l1Fee": "0x1db484defe"});
        assert_eq!(
            receipt_fee(Chain::Optimism, &op, None),
            Ok(21_000 * 0x18815 + 0x001d_b484_defe)
        );
        assert_eq!(
            receipt_fee(Chain::Ethereum, &op, None),
            Ok(21_000 * 0x18815)
        );
        let dep = serde_json::json!({"type": "0x7e", "gasUsed": "0x5208",
            "effectiveGasPrice": "0x0"});
        assert_eq!(receipt_fee(Chain::Base, &dep, None), Ok(0));
        let arb = serde_json::json!({"type": "0x64", "gasUsed": "0x0"});
        assert_eq!(receipt_fee(Chain::Arbitrum, &arb, None), Ok(0));
        assert!(receipt_fee(Chain::Ethereum, &arb, None).is_err());
        let retry = serde_json::json!({"type": "0x68", "gasUsed": "0x5208"});
        assert!(receipt_fee(Chain::Arbitrum, &retry, None).is_err());
        let operator = serde_json::json!({"type": "0x2", "gasUsed": "0x5208",
            "effectiveGasPrice": "0x1", "operatorFeeScalar": "0x5"});
        assert!(receipt_fee(Chain::Base, &operator, None).is_err());
    }
}
