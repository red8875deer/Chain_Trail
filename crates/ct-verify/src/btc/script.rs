//! Output scripts read from their bytes: the script type, the address they pay (if any),
//! and scripts written out as assembly the way Esplora writes them. Separate from the
//! provider's JSON parsing, which these check.

use bech32::Fe32;

/// The standard script types (named as `ct_core::ScriptType`), or `Other` for anything else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    P2pk,
    P2pkh([u8; 20]),
    P2sh([u8; 20]),
    P2wpkh,
    P2wsh,
    P2tr,
    Multisig,
    OpReturn,
    /// Another witness program (version 1 to 16, or a future length): has an address but no
    /// standard type name.
    WitnessOther,
    Other,
}

const OP_0: u8 = 0x00;
const OP_PUSHNUM_1: u8 = 0x51;
const OP_PUSHNUM_16: u8 = 0x60;
const OP_RETURN: u8 = 0x6a;
const OP_DUP: u8 = 0x76;
const OP_EQUAL: u8 = 0x87;
const OP_EQUALVERIFY: u8 = 0x88;
const OP_HASH160: u8 = 0xa9;
const OP_CHECKSIG: u8 = 0xac;
const OP_CHECKMULTISIG: u8 = 0xae;

/// The witness version and program of a witness output (BIP 141: a version opcode, then
/// one push of 2 to 40 bytes, nothing else).
pub fn witness_program(s: &[u8]) -> Option<(u8, &[u8])> {
    if s.len() < 4 || s.len() > 42 {
        return None;
    }
    let version = match s[0] {
        OP_0 => 0,
        v @ OP_PUSHNUM_1..=OP_PUSHNUM_16 => v - OP_PUSHNUM_1 + 1,
        _ => return None,
    };
    let len = s[1] as usize;
    (2..=40).contains(&len).then_some(())?;
    (s.len() == len + 2).then_some((version, &s[2..]))
}

fn is_multisig(s: &[u8]) -> bool {
    // OP_m <pubkey>... OP_n OP_CHECKMULTISIG, with n pubkeys of 33 or 65 bytes.
    if s.len() < 3 || s[s.len() - 1] != OP_CHECKMULTISIG {
        return false;
    }
    let small = |b: u8| {
        (OP_PUSHNUM_1..=OP_PUSHNUM_16)
            .contains(&b)
            .then(|| b - OP_PUSHNUM_1 + 1)
    };
    let (Some(m), Some(n)) = (small(s[0]), small(s[s.len() - 2])) else {
        return false;
    };
    let mut at = 1;
    let mut keys = 0;
    while at < s.len() - 2 {
        let len = s[at] as usize;
        if len != 33 && len != 65 {
            return false;
        }
        at += 1 + len;
        keys += 1;
    }
    at == s.len() - 2 && keys == n && m <= n
}

pub fn classify(s: &[u8]) -> Kind {
    if let Some((version, program)) = witness_program(s) {
        return match (version, program.len()) {
            (0, 20) => Kind::P2wpkh,
            (0, 32) => Kind::P2wsh,
            (1, 32) => Kind::P2tr,
            (0, _) => Kind::Other,
            _ => Kind::WitnessOther,
        };
    }
    match s {
        [OP_DUP, OP_HASH160, 20, h @ .., OP_EQUALVERIFY, OP_CHECKSIG] if h.len() == 20 => {
            Kind::P2pkh(h.try_into().unwrap())
        }
        [OP_HASH160, 20, h @ .., OP_EQUAL] if h.len() == 20 => Kind::P2sh(h.try_into().unwrap()),
        [33, k @ .., OP_CHECKSIG] if k.len() == 33 => Kind::P2pk,
        [65, k @ .., OP_CHECKSIG] if k.len() == 65 => Kind::P2pk,
        [OP_RETURN, ..] => Kind::OpReturn,
        _ if is_multisig(s) => Kind::Multisig,
        _ => Kind::Other,
    }
}

/// The mainnet address an output script pays, as Esplora gives it (P2PK, bare multisig,
/// OP_RETURN and non-standard scripts have none).
pub fn address(s: &[u8]) -> Option<String> {
    let base58 = |prefix: u8, h: &[u8; 20]| {
        let mut v = vec![prefix];
        v.extend_from_slice(h);
        bs58::encode(v).with_check().into_string()
    };
    match classify(s) {
        Kind::P2pkh(h) => Some(base58(0x00, &h)),
        Kind::P2sh(h) => Some(base58(0x05, &h)),
        Kind::P2wpkh | Kind::P2wsh | Kind::P2tr | Kind::WitnessOther => {
            let (version, program) = witness_program(s)?;
            let v = Fe32::try_from(version).ok()?;
            bech32::segwit::encode(bech32::hrp::BC, v, program).ok()
        }
        _ => None,
    }
}

fn opcode_name(op: u8) -> String {
    let fixed = match op {
        0x00 => "OP_0",
        0x4f => "OP_PUSHNUM_NEG1",
        0x50 => "OP_RESERVED",
        0x61 => "OP_NOP",
        0x62 => "OP_VER",
        0x63 => "OP_IF",
        0x64 => "OP_NOTIF",
        0x65 => "OP_VERIF",
        0x66 => "OP_VERNOTIF",
        0x67 => "OP_ELSE",
        0x68 => "OP_ENDIF",
        0x69 => "OP_VERIFY",
        0x6a => "OP_RETURN",
        0x6b => "OP_TOALTSTACK",
        0x6c => "OP_FROMALTSTACK",
        0x6d => "OP_2DROP",
        0x6e => "OP_2DUP",
        0x6f => "OP_3DUP",
        0x70 => "OP_2OVER",
        0x71 => "OP_2ROT",
        0x72 => "OP_2SWAP",
        0x73 => "OP_IFDUP",
        0x74 => "OP_DEPTH",
        0x75 => "OP_DROP",
        0x76 => "OP_DUP",
        0x77 => "OP_NIP",
        0x78 => "OP_OVER",
        0x79 => "OP_PICK",
        0x7a => "OP_ROLL",
        0x7b => "OP_ROT",
        0x7c => "OP_SWAP",
        0x7d => "OP_TUCK",
        0x7e => "OP_CAT",
        0x7f => "OP_SUBSTR",
        0x80 => "OP_LEFT",
        0x81 => "OP_RIGHT",
        0x82 => "OP_SIZE",
        0x83 => "OP_INVERT",
        0x84 => "OP_AND",
        0x85 => "OP_OR",
        0x86 => "OP_XOR",
        0x87 => "OP_EQUAL",
        0x88 => "OP_EQUALVERIFY",
        0x89 => "OP_RESERVED1",
        0x8a => "OP_RESERVED2",
        0x8b => "OP_1ADD",
        0x8c => "OP_1SUB",
        0x8d => "OP_2MUL",
        0x8e => "OP_2DIV",
        0x8f => "OP_NEGATE",
        0x90 => "OP_ABS",
        0x91 => "OP_NOT",
        0x92 => "OP_0NOTEQUAL",
        0x93 => "OP_ADD",
        0x94 => "OP_SUB",
        0x95 => "OP_MUL",
        0x96 => "OP_DIV",
        0x97 => "OP_MOD",
        0x98 => "OP_LSHIFT",
        0x99 => "OP_RSHIFT",
        0x9a => "OP_BOOLAND",
        0x9b => "OP_BOOLOR",
        0x9c => "OP_NUMEQUAL",
        0x9d => "OP_NUMEQUALVERIFY",
        0x9e => "OP_NUMNOTEQUAL",
        0x9f => "OP_LESSTHAN",
        0xa0 => "OP_GREATERTHAN",
        0xa1 => "OP_LESSTHANOREQUAL",
        0xa2 => "OP_GREATERTHANOREQUAL",
        0xa3 => "OP_MIN",
        0xa4 => "OP_MAX",
        0xa5 => "OP_WITHIN",
        0xa6 => "OP_RIPEMD160",
        0xa7 => "OP_SHA1",
        0xa8 => "OP_SHA256",
        0xa9 => "OP_HASH160",
        0xaa => "OP_HASH256",
        0xab => "OP_CODESEPARATOR",
        0xac => "OP_CHECKSIG",
        0xad => "OP_CHECKSIGVERIFY",
        0xae => "OP_CHECKMULTISIG",
        0xaf => "OP_CHECKMULTISIGVERIFY",
        0xb0 => "OP_NOP1",
        0xb1 => "OP_CLTV",
        0xb2 => "OP_CSV",
        0xb3 => "OP_NOP4",
        0xb4 => "OP_NOP5",
        0xb5 => "OP_NOP6",
        0xb6 => "OP_NOP7",
        0xb7 => "OP_NOP8",
        0xb8 => "OP_NOP9",
        0xb9 => "OP_NOP10",
        0xba => "OP_CHECKSIGADD",
        0xff => "OP_INVALIDOPCODE",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_string();
    }
    match op {
        0x01..=0x4b => format!("OP_PUSHBYTES_{op}"),
        0x51..=0x60 => format!("OP_PUSHNUM_{}", op - 0x50),
        _ => format!("OP_RETURN_{op}"),
    }
}

/// A script as assembly, in the form Esplora gives `inner_witnessscript_asm`
/// (`OP_PUSHNUM_2 OP_PUSHBYTES_33 02… OP_PUSHNUM_2 OP_CHECKMULTISIG`).
pub fn asm(s: &[u8]) -> Result<String, String> {
    let mut out: Vec<String> = Vec::new();
    let mut at = 0;
    while at < s.len() {
        let op = s[at];
        at += 1;
        let push = match op {
            0x01..=0x4b => Some(op as usize),
            0x4c..=0x4e => {
                let n = match op {
                    0x4c => 1,
                    0x4d => 2,
                    _ => 4,
                };
                let len_bytes = s.get(at..at + n).ok_or("push length past the end")?;
                at += n;
                let mut len = 0usize;
                for (k, b) in len_bytes.iter().enumerate() {
                    len |= (*b as usize) << (8 * k);
                }
                out.push(
                    ["OP_PUSHDATA1", "OP_PUSHDATA2", "OP_PUSHDATA4"][(op - 0x4c) as usize].into(),
                );
                Some(len)
            }
            _ => None,
        };
        match push {
            Some(len) => {
                if op <= 0x4b {
                    out.push(opcode_name(op));
                }
                let data = s
                    .get(at..at + len)
                    .ok_or("push past the end of the script")?;
                at += len;
                out.push(hex::encode(data));
            }
            None => out.push(opcode_name(op)),
        }
    }
    Ok(out.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(s: &str) -> Vec<u8> {
        hex::decode(s).unwrap()
    }

    #[test]
    fn addresses_of_each_standard_type() {
        // P2PKH paying the genesis address's key hash.
        let p2pkh = h("76a91462e907b15cbf27d5425399ebf6f0fb50ebb88f1888ac");
        assert!(matches!(classify(&p2pkh), Kind::P2pkh(_)));
        assert_eq!(
            address(&p2pkh).unwrap(),
            "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"
        );
        // Native segwit v0 key hash (BIP 173 test vector).
        let p2wpkh = h("0014751e76e8199196d454941c45d1b3a323f1433bd6");
        assert_eq!(classify(&p2wpkh), Kind::P2wpkh);
        assert_eq!(
            address(&p2wpkh).unwrap(),
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"
        );
        // Taproot (BIP 350 test vector).
        let p2tr = h("512079be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798");
        assert_eq!(classify(&p2tr), Kind::P2tr);
        assert_eq!(
            address(&p2tr).unwrap(),
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj0"
        );
        assert_eq!(classify(&h("6a0568656c6c6f")), Kind::OpReturn);
        assert_eq!(address(&h("6a0568656c6c6f")), None);
    }

    #[test]
    fn witness_script_as_esplora_writes_it() {
        let s = h(
            "5221037f0aff6d6aa9d35467901c84fead8e0ff0b728dd0c161bcaa08d0e2701d22fc62102e422470f39c7d278f916dde3f2962fb2976f67a67d99de2c4a2e2c76d8c1e4e852ae",
        );
        assert_eq!(classify(&s), Kind::Multisig);
        assert_eq!(
            asm(&s).unwrap(),
            "OP_PUSHNUM_2 OP_PUSHBYTES_33 037f0aff6d6aa9d35467901c84fead8e0ff0b728dd0c161bcaa08d0e2701d22fc6 OP_PUSHBYTES_33 02e422470f39c7d278f916dde3f2962fb2976f67a67d99de2c4a2e2c76d8c1e4e8 OP_PUSHNUM_2 OP_CHECKMULTISIG"
        );
        assert!(asm(&h("4c05aabb")).is_err());
    }
}
