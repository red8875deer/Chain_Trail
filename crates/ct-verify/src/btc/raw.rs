//! Raw Bitcoin transactions: parsed from their bytes and hashed, so a transaction's content
//! is proved by its txid rather than trusted from a data source.

use sha2::{Digest, Sha256};

/// Double SHA-256.
pub fn sha256d(bytes: &[u8]) -> [u8; 32] {
    let first = Sha256::digest(bytes);
    Sha256::digest(first).into()
}

/// A hash as Bitcoin shows it (byte order reversed), lowercase hex.
pub fn display_hex(hash: &[u8; 32]) -> String {
    let mut h = *hash;
    h.reverse();
    hex::encode(h)
}

/// The internal byte order of a hash shown as hex (reversed).
pub fn from_display_hex(s: &str) -> Result<[u8; 32], String> {
    let v = hex::decode(s).map_err(|e| format!("{s}: {e}"))?;
    let mut h: [u8; 32] = v.try_into().map_err(|_| format!("{s}: not 32 bytes"))?;
    h.reverse();
    Ok(h)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawInput {
    /// Display hex; all zeros for a coinbase input.
    pub prev_txid: String,
    pub prev_vout: u32,
    pub script_sig: Vec<u8>,
    pub sequence: u32,
    pub witness: Vec<Vec<u8>>,
}

impl RawInput {
    pub fn is_coinbase(&self) -> bool {
        self.prev_vout == u32::MAX && self.prev_txid.bytes().all(|b| b == b'0')
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawOutput {
    pub value: u64,
    pub script: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTx {
    /// Double SHA-256 of the transaction without its witness data, display hex.
    pub txid: String,
    pub version: u32,
    pub inputs: Vec<RawInput>,
    pub outputs: Vec<RawOutput>,
    pub locktime: u32,
    /// BIP 141 weight: stripped size × 3 + total size.
    pub weight: u64,
}

impl RawTx {
    pub fn vsize(&self) -> u64 {
        self.weight.div_ceil(4)
    }

    pub fn is_coinbase(&self) -> bool {
        self.inputs.len() == 1 && self.inputs[0].is_coinbase()
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or_else(|| format!("transaction ends early (needed {n} bytes at {})", self.at))?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    /// CompactSize, minimally encoded (as consensus requires).
    fn varint(&mut self) -> Result<u64, String> {
        let first = self.take(1)?[0];
        let (v, min) = match first {
            0xfd => (
                u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as u64,
                0xfd,
            ),
            0xfe => (
                u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as u64,
                0x1_0000,
            ),
            0xff => (
                u64::from_le_bytes(self.take(8)?.try_into().unwrap()),
                0x1_0000_0000,
            ),
            n => return Ok(n as u64),
        };
        if v < min {
            return Err(format!("non-minimal length encoding at {}", self.at));
        }
        Ok(v)
    }

    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let n = self.varint()?;
        let n = usize::try_from(n).map_err(|_| "length too large".to_string())?;
        Ok(self.take(n)?.to_vec())
    }

    /// A count of items, each at least `min_size` bytes: refused when the rest of the
    /// transaction cannot hold that many (a malformed length would otherwise allocate wildly).
    fn count(&mut self, min_size: usize) -> Result<usize, String> {
        let n = self.varint()?;
        let left = (self.b.len() - self.at) as u64;
        if n.saturating_mul(min_size as u64) > left {
            return Err(format!("count {n} does not fit in the transaction"));
        }
        Ok(n as usize)
    }
}

/// Parse a serialized transaction (with or without witness data). Every byte must be used.
pub fn parse(bytes: &[u8]) -> Result<RawTx, String> {
    let mut r = Reader { b: bytes, at: 0 };
    let version = r.u32()?;
    let segwit = bytes.len() > 6 && bytes[4] == 0x00 && bytes[5] == 0x01;
    if segwit {
        r.take(2)?;
    }
    let body_start = r.at;
    let n_in = r.count(41)?;
    if n_in == 0 {
        return Err("no inputs".into());
    }
    let mut inputs = Vec::with_capacity(n_in);
    for _ in 0..n_in {
        let mut prev: [u8; 32] = r.take(32)?.try_into().unwrap();
        prev.reverse();
        let prev_vout = r.u32()?;
        let script_sig = r.bytes()?;
        let sequence = r.u32()?;
        inputs.push(RawInput {
            prev_txid: hex::encode(prev),
            prev_vout,
            script_sig,
            sequence,
            witness: Vec::new(),
        });
    }
    let n_out = r.count(9)?;
    let mut outputs = Vec::with_capacity(n_out);
    for _ in 0..n_out {
        let value = r.u64()?;
        let script = r.bytes()?;
        outputs.push(RawOutput { value, script });
    }
    let body_end = r.at;
    if segwit {
        for input in &mut inputs {
            let items = r.count(1)?;
            for _ in 0..items {
                input.witness.push(r.bytes()?);
            }
        }
        if inputs.iter().all(|i| i.witness.is_empty()) {
            return Err("segwit marker without witness data".into());
        }
    }
    let locktime = r.u32()?;
    if r.at != bytes.len() {
        return Err(format!(
            "{} bytes left after the transaction",
            bytes.len() - r.at
        ));
    }
    // The txid commits to everything but the witness: version, inputs, outputs, locktime.
    let mut stripped = Vec::with_capacity(bytes.len());
    stripped.extend_from_slice(&bytes[..4]);
    stripped.extend_from_slice(&bytes[body_start..body_end]);
    stripped.extend_from_slice(&bytes[bytes.len() - 4..]);
    let txid = display_hex(&sha256d(&stripped));
    let weight = stripped.len() as u64 * 3 + bytes.len() as u64;
    Ok(RawTx {
        txid,
        version,
        inputs,
        outputs,
        locktime,
        weight,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first Bitcoin payment (block 170): Satoshi to Hal Finney.
    const TX_170: &str = "0100000001c997a5e56e104102fa209c6a852dd90660a20b2d9c352423edce25857fcd3704000000004847304402204e45e16932b8af514961a1d3a1a25fdf3f4f7732e9d624c6c61548ab5fb8cd410220181522ec8eca07de4860a4acdd12909d831cc56cbbac4622082221a8768d1d0901ffffffff0200ca9a3b00000000434104ae1a62fe09c5f51b13905f07f06b99a2f7159b2225f374cd378d71302fa28414e7aab37397f554a7df5f142c21c1b7303b8a0626f1baded5c72a704f7e6cd84cac00286bee0000000043410411db93e1dcdb8a016b49840f8c53bc1eb68a382e97b1482ecad7b148a6909a5cb2e0eaddfb84ccf9744464f82e160bfa9b8b64f9d4c03f999b8643f656b412a3ac00000000";

    #[test]
    fn legacy_transaction_hashes_to_its_txid() {
        let t = parse(&hex::decode(TX_170).unwrap()).unwrap();
        assert_eq!(
            t.txid,
            "f4184fc596403b9d638783cf57adfe4c75c605f6356fbc91338530e9831e9e16"
        );
        assert_eq!(t.inputs.len(), 1);
        assert_eq!(
            t.inputs[0].prev_txid,
            "0437cd7f8525ceed2324359c2d0ba26006d92d856a9c20fa0241106ee5a597c9"
        );
        assert_eq!(t.outputs[0].value, 1_000_000_000);
        assert_eq!(t.outputs[1].value, 4_000_000_000);
        assert_eq!(t.weight, TX_170.len() as u64 / 2 * 4);
    }

    #[test]
    fn malformed_bytes_are_refused() {
        let mut b = hex::decode(TX_170).unwrap();
        b.push(0);
        assert!(parse(&b).is_err());
        assert!(parse(&b[..100]).is_err());
        // A huge input count is refused before anything is allocated.
        assert!(
            parse(&[
                1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff
            ])
            .is_err()
        );
    }
}
