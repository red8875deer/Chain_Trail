//! Chain data adapters.
//!
//! Each data source implements a per-chain trait and converts its API responses into
//! `ct-core` types. Sources are free public APIs by default (see `docs/DATA_SOURCES.md`);
//! every adapter takes a base URL so a self-hosted node can be used instead.

pub mod account;
pub mod alchemy;
pub mod bitcoin;
pub mod bridges;
pub mod error;
pub mod esplora;
pub mod evm;
#[cfg(test)]
mod fixtures;
pub mod http;
pub mod network;
pub mod sourcify;
pub mod trongrid;
pub mod tronscan;
mod window;
pub mod withdrawals;

pub use account::{AccountProvider, FallbackAccount, KeySource};
pub use alchemy::{ALCHEMY_HOST, ALCHEMY_URL, Alchemy, KEY_REQUIRED};
pub use bitcoin::{BitcoinProvider, FallbackBitcoin};
pub use error::{ProviderError, Result};
pub use esplora::Esplora;
pub use http::{HostKeys, HttpClient, HttpConfig, Transport};
pub use network::Network;
pub use sourcify::{SIGNATURES_HOST, SOURCIFY_HOST, Sourcify};
pub use trongrid::TronGrid;
pub use tronscan::Tronscan;

/// Minimum gap between requests to each free account-chain source. Conservative:
/// api.trongrid.io and apilist.tronscanapi.com publish no keyless limit.
pub const PUBLIC_HOST_INTERVALS: &[(&str, std::time::Duration)] = &[
    // About 2 requests a second: a long trace at 3-5 a second was refused so often that it
    // took three times as long (2026-11-29). The client also slows a host down by itself
    // when it refuses (see `http`).
    ("api.trongrid.io", std::time::Duration::from_millis(500)),
    (
        "apilist.tronscanapi.com",
        std::time::Duration::from_millis(1000),
    ),
    // Infura's free plan (the Ethereum verifier, ADR-0023): 500 credits a second; a log
    // search costs 255, a node call 80. About two requests a second stays under it.
    ("mainnet.infura.io", std::time::Duration::from_millis(520)),
    // Sourcify (contract and method names, ADR-0024): no published limit; a few requests a
    // second at most.
    ("sourcify.dev", std::time::Duration::from_millis(250)),
    (
        "api.4byte.sourcify.dev",
        std::time::Duration::from_millis(250),
    ),
    // Alchemy's free plan: 300 compute units a second. The reader paces itself by compute
    // units (a Transfers API call costs 120, a node call 20); this only spaces requests.
    (
        "eth-mainnet.g.alchemy.com",
        std::time::Duration::from_millis(50),
    ),
];

/// Hosts that need longer than the default timeout (none now: the one that did, the former
/// Ethereum second index, is gone; ADR-0019).
pub const PUBLIC_HOST_TIMEOUTS: &[(&str, std::time::Duration)] = &[];

/// TronGrid's host: the user's optional free key (ADR-0020) goes to it in [`TRON_KEY_HEADER`].
pub const TRONGRID_HOST: &str = "api.trongrid.io";
/// Tronscan's API host: the user's optional free key (ADR-0020) goes to it in
/// [`TRON_KEY_HEADER`].
pub const TRONSCAN_HOST: &str = "apilist.tronscanapi.com";
/// The header both TronGrid and Tronscan read a key from (a made-up key: HTTP 401
/// `{"Error":"ApiKey not exists"}` from both, checked 2026-12-07).
pub const TRON_KEY_HEADER: &str = "TRON-PRO-API-KEY";

/// Gaps between requests while a key is set for a host (ADR-0020), measured with real free
/// keys on 2026-12-07 (DATA_SOURCES.md): neither publishes fixed numbers. Going over locks a
/// key out for a while ("…suspended for 30 s" from TronGrid above about 3 a second;
/// "frequency limit(5) … suspended for 17 s" from Tronscan), so these stay below.
pub const KEYED_HOST_INTERVALS: &[(&str, std::time::Duration)] = &[
    (TRONGRID_HOST, std::time::Duration::from_millis(400)),
    (TRONSCAN_HOST, std::time::Duration::from_millis(250)),
];

/// Send the user's Tron keys from now on (`None`: no key for that host).
pub fn set_tron_keys(keys: &HostKeys, trongrid: Option<String>, tronscan: Option<String>) {
    keys.set(TRONGRID_HOST, TRON_KEY_HEADER, trongrid);
    keys.set(TRONSCAN_HOST, TRON_KEY_HEADER, tronscan);
}

/// Whether `key` has the shape of a TronGrid or Tronscan key (both are UUIDs today; a
/// little looser, so a format change does not lock users out).
pub fn is_tron_key(key: &str) -> bool {
    (20..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The shared HTTP settings with [`PUBLIC_HOST_INTERVALS`] and [`PUBLIC_HOST_TIMEOUTS`]
/// applied.
pub fn public_http_config() -> HttpConfig {
    let mut config = HttpConfig::default();
    for (host, gap) in KEYED_HOST_INTERVALS {
        config.keyed_intervals.insert((*host).to_string(), *gap);
    }
    for (host, gap) in PUBLIC_HOST_INTERVALS {
        config.host_intervals.insert((*host).to_string(), *gap);
    }
    for (host, t) in PUBLIC_HOST_TIMEOUTS {
        config.host_timeouts.insert((*host).to_string(), *t);
    }
    config
}

/// One rate-limited client for every public source; clones share its limits, so pass clones
/// of one client to every provider of the app.
pub fn default_http_client() -> Result<HttpClient> {
    HttpClient::new(public_http_config())
}

/// [`default_http_client`] sending the keys in `keys` (shared: a key set there later applies
/// to this client too).
pub fn http_client_with_keys(keys: HostKeys) -> Result<HttpClient> {
    HttpClient::new(HttpConfig {
        keys,
        ..public_http_config()
    })
}

/// Ethereum from Alchemy with the key `key` gives (ADR-0023): without one, every call fails
/// with [`ProviderError::KeyRequired`]. The key is read for every request.
pub fn ethereum_provider(http: HttpClient, key: KeySource) -> Alchemy {
    Alchemy::mainnet(key, http.clone()).with_names(std::sync::Arc::new(Sourcify::new(http)))
}

/// An EVM chain (Ethereum or a rollup, ADR-0026) from Alchemy with the key `key` gives; the
/// same key serves every network. `None` for Bitcoin and Tron.
pub fn evm_provider(chain: ct_core::Chain, http: HttpClient, key: KeySource) -> Option<Alchemy> {
    let net = Network::of(chain)?;
    Some(Alchemy::on(net, key, http.clone()).with_names(std::sync::Arc::new(Sourcify::new(http))))
}

/// Tron from api.trongrid.io with apilist.tronscanapi.com as fallback (for `account`,
/// `tx` and the tip; Tronscan cannot page history). `account` asks Tronscan first: it
/// counts activity exactly, TronGrid only up to one page. TronGrid takes TRC-20 rows' block
/// heights from Tronscan's transfer list (50 a request instead of one lookup each).
pub fn tron_provider(http: HttpClient) -> FallbackAccount {
    FallbackAccount::new(vec![
        Box::new(
            TronGrid::mainnet(http.clone()).with_tronscan_heights(
                "apilist.tronscanapi.com",
                "https://apilist.tronscanapi.com",
            ),
        ),
        Box::new(Tronscan::mainnet(http)),
    ])
    .with_account_order(&[1, 0])
}

/// [`tron_provider`] with its own [`default_http_client`].
pub fn default_tron_provider() -> Result<FallbackAccount> {
    Ok(tron_provider(default_http_client()?))
}

/// A Bitcoin provider using mempool.space with blockstream.info as fallback,
/// sharing one rate-limited HTTP client.
pub fn default_bitcoin_provider() -> Result<FallbackBitcoin> {
    let http = HttpClient::new(HttpConfig::default())?;
    Ok(FallbackBitcoin::new(vec![
        Box::new(Esplora::mempool_space(http.clone())),
        Box::new(Esplora::blockstream(http)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_providers() {
        let eth = ethereum_provider(default_http_client().unwrap(), std::sync::Arc::new(|| None));
        assert_eq!(eth.chain(), ct_core::Chain::Ethereum);
        assert_eq!(eth.name(), "eth-mainnet.g.alchemy.com");
        let tron = default_tron_provider().unwrap();
        assert_eq!(tron.chain(), ct_core::Chain::Tron);
        assert_eq!(tron.name(), "api.trongrid.io");
        let config = public_http_config();
        assert_eq!(
            config.host_intervals["eth-mainnet.g.alchemy.com"],
            std::time::Duration::from_millis(50)
        );
        assert_eq!(
            config.host_intervals["mainnet.infura.io"],
            std::time::Duration::from_millis(520)
        );
        assert!(config.user_agent.starts_with("chaintrail/"));
        assert_eq!(
            config.keyed_intervals[TRONGRID_HOST],
            std::time::Duration::from_millis(400)
        );
        assert!(is_tron_key("0b2c4d6e-1a3b-4c5d-8e9f-0a1b2c3d4e5f"));
        assert!(!is_tron_key("short"));
        assert!(!is_tron_key("0b2c4d6e 1a3b 4c5d 8e9f 0a1b2c3d4e5f"));
    }
}
