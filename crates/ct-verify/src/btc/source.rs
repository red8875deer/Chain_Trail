//! Where the verifier reads Bitcoin data: raw transactions, Merkle proofs and block headers
//! (proofs), and spend status and address counts (cross-checked between sources). Its own
//! request and parsing code, so a bug in the provider adapter cannot pass its own check.

use std::sync::Arc;

use async_trait::async_trait;
use ct_providers::{HttpClient, ProviderError, Result, Transport};
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MerkleProof {
    pub block_height: u64,
    /// Sibling hashes from the leaf up, display hex.
    pub merkle: Vec<String>,
    pub pos: u64,
}

/// Where an output went, as a source states it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spend {
    pub spent: bool,
    pub txid: Option<String>,
    pub vin: Option<u32>,
    /// `None` while the spend is unconfirmed.
    pub block_height: Option<u64>,
}

/// An address's confirmed activity counts, as a source states them now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub tx_count: u64,
    pub funded_txo_count: u64,
    pub spent_txo_count: u64,
}

#[async_trait]
pub trait ProofSource: Send + Sync {
    fn name(&self) -> &str;
    async fn tip_height(&self) -> Result<u64>;
    /// The serialized transaction (with witness data).
    async fn raw_tx(&self, txid: &str) -> Result<Vec<u8>>;
    async fn merkle_proof(&self, txid: &str) -> Result<MerkleProof>;
    /// The hash of the block at `height` in this source's best chain.
    async fn block_hash_at(&self, height: u64) -> Result<String>;
    /// The 80-byte header of a block.
    async fn block_header(&self, hash: &str) -> Result<Vec<u8>>;
    /// The block a transaction is in now (`None`: unconfirmed).
    async fn tx_block(&self, txid: &str) -> Result<Option<(u64, String)>>;
    async fn outspends(&self, txid: &str) -> Result<Vec<Spend>>;
    async fn address_counts(&self, address: &str) -> Result<Counts>;
}

/// An Esplora API (mempool.space, blockstream.info, or a self-hosted one).
pub struct EsploraProofs {
    name: String,
    base: String,
    transport: Arc<dyn Transport>,
}

impl EsploraProofs {
    pub fn new(
        name: impl Into<String>,
        base: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        EsploraProofs {
            name: name.into(),
            base: base.into().trim_end_matches('/').to_string(),
            transport,
        }
    }

    pub fn mempool_space(http: HttpClient) -> Self {
        Self::new("mempool.space", "https://mempool.space/api", Arc::new(http))
    }

    pub fn blockstream(http: HttpClient) -> Self {
        Self::new(
            "blockstream.info",
            "https://blockstream.info/api",
            Arc::new(http),
        )
    }

    async fn text(&self, path: &str) -> Result<String> {
        let url = format!("{}{path}", self.base);
        Ok(self
            .transport
            .get_text(&self.name, &url)
            .await?
            .trim()
            .to_string())
    }

    async fn json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        let body = self.text(path).await?;
        serde_json::from_str(&body).map_err(|e| self.bad(format!("{path}: {e}")))
    }

    fn bad(&self, detail: String) -> ProviderError {
        ProviderError::BadResponse {
            source_name: self.name.clone(),
            detail,
        }
    }

    fn hex(&self, path: &str, body: &str) -> Result<Vec<u8>> {
        hex::decode(body).map_err(|e| self.bad(format!("{path}: not hex: {e}")))
    }
}

fn check_hash(s: &str) -> Result<&str> {
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(s)
    } else {
        Err(ProviderError::InvalidInput(format!("not a hash: {s}")))
    }
}

#[derive(Deserialize)]
struct Status {
    confirmed: bool,
    block_height: Option<u64>,
    block_hash: Option<String>,
}

#[derive(Deserialize)]
struct Outspend {
    spent: bool,
    txid: Option<String>,
    vin: Option<u32>,
    status: Option<Status>,
}

#[derive(Deserialize)]
struct Stats {
    tx_count: u64,
    funded_txo_count: u64,
    spent_txo_count: u64,
}

#[derive(Deserialize)]
struct AddressInfo {
    chain_stats: Stats,
}

#[async_trait]
impl ProofSource for EsploraProofs {
    fn name(&self) -> &str {
        &self.name
    }

    async fn tip_height(&self) -> Result<u64> {
        let t = self.text("/blocks/tip/height").await?;
        t.parse()
            .map_err(|_| self.bad(format!("tip height not a number: {t}")))
    }

    async fn raw_tx(&self, txid: &str) -> Result<Vec<u8>> {
        let path = format!("/tx/{}/hex", check_hash(txid)?);
        let body = self.text(&path).await?;
        self.hex(&path, &body)
    }

    async fn merkle_proof(&self, txid: &str) -> Result<MerkleProof> {
        self.json(&format!("/tx/{}/merkle-proof", check_hash(txid)?))
            .await
    }

    async fn block_hash_at(&self, height: u64) -> Result<String> {
        let h = self.text(&format!("/block-height/{height}")).await?;
        check_hash(&h)
            .map(str::to_ascii_lowercase)
            .map_err(|_| self.bad(format!("block at {height}: not a hash: {h}")))
    }

    async fn block_header(&self, hash: &str) -> Result<Vec<u8>> {
        let path = format!("/block/{}/header", check_hash(hash)?);
        let body = self.text(&path).await?;
        self.hex(&path, &body)
    }

    async fn tx_block(&self, txid: &str) -> Result<Option<(u64, String)>> {
        let s: Status = self
            .json(&format!("/tx/{}/status", check_hash(txid)?))
            .await?;
        Ok(match (s.confirmed, s.block_height, s.block_hash) {
            (true, Some(h), Some(b)) => Some((h, b)),
            (true, ..) => return Err(self.bad(format!("{txid}: confirmed without a block"))),
            _ => None,
        })
    }

    async fn outspends(&self, txid: &str) -> Result<Vec<Spend>> {
        let v: Vec<Outspend> = self
            .json(&format!("/tx/{}/outspends", check_hash(txid)?))
            .await?;
        Ok(v.into_iter()
            .map(|o| Spend {
                spent: o.spent,
                txid: o.txid,
                vin: o.vin,
                block_height: o
                    .status
                    .filter(|s| s.confirmed)
                    .and_then(|s| s.block_height),
            })
            .collect())
    }

    async fn address_counts(&self, address: &str) -> Result<Counts> {
        if !address.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(ProviderError::InvalidInput(format!(
                "not an address: {address}"
            )));
        }
        let a: AddressInfo = self.json(&format!("/address/{address}")).await?;
        Ok(Counts {
            tx_count: a.chain_stats.tx_count,
            funded_txo_count: a.chain_stats.funded_txo_count,
            spent_txo_count: a.chain_stats.spent_txo_count,
        })
    }
}
