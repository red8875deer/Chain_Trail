//! Block headers and Merkle proofs: a transaction is in a block if its Merkle branch leads to
//! the root in the block's header, and the header is real if its hash meets the
//! proof-of-work target it states (no easier than Bitcoin's minimum difficulty).

use super::raw::{display_hex, from_display_hex, sha256d};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// Display hex.
    pub hash: String,
    pub prev_hash: String,
    /// Internal byte order.
    pub merkle_root: [u8; 32],
    pub time: u32,
    pub bits: u32,
}

/// The easiest target Bitcoin allows (difficulty 1, `bits` 0x1d00ffff), big-endian.
fn pow_limit() -> [u8; 32] {
    let mut t = [0u8; 32];
    t[4] = 0xff;
    t[5] = 0xff;
    t
}

/// The target `bits` encodes, big-endian; `None` if negative or overflowing.
pub fn target(bits: u32) -> Option<[u8; 32]> {
    let exponent = (bits >> 24) as usize;
    let mantissa = bits & 0x007f_ffff;
    if bits & 0x0080_0000 != 0 || exponent > 32 {
        return None;
    }
    let mut t = [0u8; 32];
    let m = mantissa.to_be_bytes(); // [0, a, b, c]
    for (k, byte) in m[1..].iter().enumerate() {
        // Byte k of the 3-byte mantissa sits at position 32 - exponent + k.
        let pos = 32 + k;
        if pos < exponent {
            continue;
        }
        let pos = pos - exponent;
        if pos < 32 {
            t[pos] = *byte;
        } else if *byte != 0 {
            // Shifted below the last byte: only zeros may be dropped (exponent < 3).
            return None;
        }
    }
    Some(t)
}

/// Parse an 80-byte header and check its proof of work.
pub fn parse(bytes: &[u8]) -> Result<Header, String> {
    let b: &[u8; 80] = bytes
        .try_into()
        .map_err(|_| format!("a block header is 80 bytes, not {}", bytes.len()))?;
    let digest = sha256d(b);
    let mut prev: [u8; 32] = b[4..36].try_into().unwrap();
    let merkle_root: [u8; 32] = b[36..68].try_into().unwrap();
    let time = u32::from_le_bytes(b[68..72].try_into().unwrap());
    let bits = u32::from_le_bytes(b[72..76].try_into().unwrap());
    let target = target(bits).ok_or_else(|| format!("invalid target bits {bits:08x}"))?;
    if target > pow_limit() {
        return Err(format!("target {bits:08x} is easier than Bitcoin allows"));
    }
    let mut value = digest;
    value.reverse(); // the hash as a big-endian number
    if value > target {
        return Err("header hash does not meet its proof-of-work target".into());
    }
    prev.reverse();
    Ok(Header {
        hash: display_hex(&digest),
        prev_hash: hex::encode(prev),
        merkle_root,
        time,
        bits,
    })
}

/// The Merkle root a transaction's branch leads to. `branch` holds the sibling hashes from
/// the leaf up (display hex, as Esplora gives them); `pos` is the transaction's position.
pub fn merkle_root(txid: &str, branch: &[String], mut pos: u64) -> Result<[u8; 32], String> {
    let mut h = from_display_hex(txid)?;
    for sibling in branch {
        let s = from_display_hex(sibling)?;
        let mut pair = [0u8; 64];
        if pos & 1 == 0 {
            pair[..32].copy_from_slice(&h);
            pair[32..].copy_from_slice(&s);
        } else {
            pair[..32].copy_from_slice(&s);
            pair[32..].copy_from_slice(&h);
        }
        h = sha256d(&pair);
        pos >>= 1;
    }
    if pos != 0 {
        return Err("position is past the end of the Merkle branch".into());
    }
    Ok(h)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The genesis block header.
    const GENESIS: &str = "0100000000000000000000000000000000000000000000000000000000000000000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa4b1e5e4a29ab5f49ffff001d1dac2b7c";

    #[test]
    fn genesis_header_meets_its_target() {
        let h = parse(&hex::decode(GENESIS).unwrap()).unwrap();
        assert_eq!(
            h.hash,
            "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f"
        );
        assert_eq!(h.time, 1_231_006_505);
        assert_eq!(h.bits, 0x1d00ffff);
        // The genesis block has one transaction: its txid is the Merkle root.
        let root = merkle_root(
            "4a5e1e4baab89f3a32518a88c31bc87f618f76673e2cc77ab2127b7afdeda33b",
            &[],
            0,
        )
        .unwrap();
        assert_eq!(root, h.merkle_root);
    }

    #[test]
    fn a_changed_header_fails_its_proof_of_work() {
        let mut b = hex::decode(GENESIS).unwrap();
        b[79] ^= 1; // another nonce
        assert!(parse(&b).is_err());
        assert!(parse(&b[..79]).is_err());
    }

    #[test]
    fn targets_from_bits() {
        assert_eq!(target(0x1d00ffff).unwrap(), pow_limit());
        let t = target(0x1715a35c).unwrap();
        // 0x15a35c × 256^(0x17 − 3): the mantissa's first byte at position 32 − 0x17 = 9.
        assert!(t[..9].iter().all(|b| *b == 0));
        assert_eq!(&t[9..12], &[0x15, 0xa3, 0x5c]);
        assert!(t[12..].iter().all(|b| *b == 0));
        assert!(target(0x1d80ffff).is_none());
        assert!(target(0x2100ffff).is_none());
    }
}
