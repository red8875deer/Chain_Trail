//! Saved real responses for the verifier's tests, and sources that misbehave on purpose.
//!
//! With `CT_RECORD_FIXTURES=1`, a URL (or JSON-RPC request) missing from a set is fetched
//! live once and saved; run one test at a time then (`-- --test-threads=1`).

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ct_providers::{HttpClient, ProviderError, Transport};

const NOT_FOUND: &str = "NOT FOUND";

/// Saved responses by URL; with `CT_RECORD_FIXTURES=1`, missing ones are fetched live once.
pub struct Fixtures {
    path: PathBuf,
    saved: Mutex<BTreeMap<String, String>>,
    live: tokio::sync::OnceCell<HttpClient>,
}

impl Fixtures {
    pub fn open(set: &str) -> Arc<Self> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(format!("{set}.json"));
        let saved = std::fs::read_to_string(&path)
            .ok()
            .map(|s| serde_json::from_str(&s).unwrap())
            .unwrap_or_default();
        Arc::new(Fixtures {
            path,
            saved: Mutex::new(saved),
            live: tokio::sync::OnceCell::new(),
        })
    }

    fn recording() -> bool {
        std::env::var("CT_RECORD_FIXTURES").is_ok_and(|v| v == "1")
    }
}

impl Fixtures {
    /// The saved answer to `key`, or (recording) the live one, saved.
    async fn answer(
        &self,
        key: &str,
        live: impl AsyncFnOnce(&HttpClient) -> ct_providers::Result<String>,
    ) -> ct_providers::Result<String> {
        let known = self.saved.lock().unwrap().get(key).cloned();
        let body = match known {
            Some(b) => b,
            None if Self::recording() => {
                let http = self
                    .live
                    .get_or_init(|| async { ct_providers::default_http_client().unwrap() })
                    .await;
                let body = match live(http).await {
                    Ok(b) => b,
                    Err(ProviderError::NotFound(_)) => NOT_FOUND.to_string(),
                    Err(e) => return Err(e),
                };
                // A "slow down" answer that comes as HTTP 200 is not data: never saved, so
                // the next attempt asks again.
                if body.contains("rate limit reached") {
                    return Ok(body);
                }
                // Merge with what other tests saved meanwhile, then write.
                let mut all: BTreeMap<String, String> = std::fs::read_to_string(&self.path)
                    .ok()
                    .map(|s| serde_json::from_str(&s).unwrap())
                    .unwrap_or_default();
                all.insert(key.to_string(), body.clone());
                std::fs::create_dir_all(self.path.parent().unwrap()).unwrap();
                std::fs::write(&self.path, serde_json::to_string_pretty(&all).unwrap()).unwrap();
                self.saved
                    .lock()
                    .unwrap()
                    .insert(key.to_string(), body.clone());
                body
            }
            None => panic!("no saved response for {key}: record it (see the file's header)"),
        };
        if body == NOT_FOUND {
            return Err(ProviderError::NotFound(key.to_string()));
        }
        Ok(body)
    }
}

#[async_trait]
impl Transport for Fixtures {
    async fn get_text(&self, source_name: &str, url: &str) -> ct_providers::Result<String> {
        self.answer(url, async |h: &HttpClient| {
            h.get_text(source_name, url).await
        })
        .await
    }

    async fn post_json_text(
        &self,
        source_name: &str,
        url: &str,
        body: &str,
    ) -> ct_providers::Result<String> {
        let key = format!("POST {url} {body}");
        self.answer(&key, async |h: &HttpClient| {
            h.post_json_text(source_name, url, body).await
        })
        .await
    }

    /// The key travels in a header, so it is never part of what is saved.
    async fn post_json_text_bearer(
        &self,
        source_name: &str,
        url: &str,
        body: &str,
        key: &str,
    ) -> ct_providers::Result<String> {
        let k = format!("POST {url} {body}");
        self.answer(&k, async |h: &HttpClient| {
            h.post_json_text_bearer(source_name, url, body, key).await
        })
        .await
    }
}

/// How an altered source changes an answer: (URL, body) to the body it serves.
pub type Change = Box<dyn Fn(&str, String) -> String + Send + Sync>;

/// A source that answers some URLs differently (a misbehaving or lagging source).
pub struct Altered {
    pub inner: Arc<Fixtures>,
    pub change: Change,
}

#[async_trait]
impl Transport for Altered {
    async fn get_text(&self, source_name: &str, url: &str) -> ct_providers::Result<String> {
        let body = self.inner.get_text(source_name, url).await?;
        Ok((self.change)(url, body))
    }

    async fn post_json_text(
        &self,
        source_name: &str,
        url: &str,
        body: &str,
    ) -> ct_providers::Result<String> {
        let answer = self.inner.post_json_text(source_name, url, body).await?;
        Ok((self.change)(&format!("POST {url} {body}"), answer))
    }
}

/// Saved answers looked up (and, recording, saved) under the URL with `secret` replaced by
/// `<key>`, so an API key is never written to a fixture; live requests use the real URL.
pub struct Redacted {
    pub inner: Arc<Fixtures>,
    pub secret: String,
}

#[async_trait]
impl Transport for Redacted {
    async fn get_text(&self, source_name: &str, url: &str) -> ct_providers::Result<String> {
        let key = url.replace(self.secret.as_str(), "<key>");
        self.inner
            .answer(&key, async |h: &HttpClient| {
                h.get_text(source_name, url).await
            })
            .await
    }

    async fn post_json_text(
        &self,
        source_name: &str,
        url: &str,
        body: &str,
    ) -> ct_providers::Result<String> {
        let key = format!("POST {} {body}", url.replace(self.secret.as_str(), "<key>"));
        self.inner
            .answer(&key, async |h: &HttpClient| {
                h.post_json_text(source_name, url, body).await
            })
            .await
    }
}

/// Not a real key: the right shape, so a leak would be visible.
pub const AL_TEST_KEY: &str = "alch_TESTKEYTESTKEYTESTK";
/// Not a real key: the right shape (32 hexadecimal digits).
pub const INFURA_TEST_KEY: &str = "0123456789abcdef0123456789abcdef";

/// `var` when set (recording), else `fallback`.
pub fn env_or(var: &str, fallback: &str) -> String {
    std::env::var(var)
        .ok()
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

/// What a trace reads from Ethereum: the app's Alchemy reader on saved answers in `set`
/// (the key goes in a header, so it is never in them).
pub fn alchemy_reader(set: &str) -> ct_providers::Alchemy {
    alchemy_reader_on(ct_providers::network::ETHEREUM, set)
}

/// The reader of `net` (Ethereum or a rollup, ADR-0026) on the saved answers of `set`.
pub fn alchemy_reader_on(net: ct_providers::Network, set: &str) -> ct_providers::Alchemy {
    let key = env_or("CT_ALCHEMY_KEY", AL_TEST_KEY);
    let reader = ct_providers::Alchemy::with_transport(
        net.alchemy_host,
        net.alchemy_url(),
        Arc::new(move || Some(key.clone())),
        Fixtures::open(set),
    )
    .network(net);
    if Fixtures::recording() {
        reader
    } else {
        reader.unpaced()
    }
}

/// A recording of what a trace reads from Alchemy: these transactions, and these whole
/// histories (address, token), each to its end.
pub async fn read_by_alchemy(
    set: &str,
    hashes: &[&str],
    histories: &[(&str, Option<&str>)],
) -> ct_trace::account::testing::AccountRecording {
    read_by_alchemy_on(ct_providers::network::ETHEREUM, set, hashes, histories).await
}

/// [`read_by_alchemy`] on `net`'s chain.
pub async fn read_by_alchemy_on(
    net: ct_providers::Network,
    set: &str,
    hashes: &[&str],
    histories: &[(&str, Option<&str>)],
) -> ct_trace::account::testing::AccountRecording {
    use ct_core::Address;
    use ct_providers::AccountProvider;
    let chain = net.chain;
    let reader = alchemy_reader_on(net, set);
    let rec = ct_trace::account::testing::AccountRecorder::new(&reader);
    for h in hashes {
        rec.tx(h).await.unwrap();
    }
    for (a, t) in histories {
        let a = Address::parse(chain, a).unwrap();
        let t = t.map(|t| Address::parse(chain, t).unwrap());
        let mut cursor: Option<String> = None;
        loop {
            let page = rec
                .history(&a, t.as_ref(), cursor.as_deref())
                .await
                .unwrap();
            match page.next {
                Some(n) => cursor = Some(n),
                None => break,
            }
        }
    }
    let tip = reader.tip_height().await.unwrap();
    let mut out = rec.into_recording();
    out.chain = Some(chain);
    out.tx_source = Some(reader.name().to_string());
    out.history_source = Some(reader.history_source());
    out.tip_height = Some(tip);
    out
}
