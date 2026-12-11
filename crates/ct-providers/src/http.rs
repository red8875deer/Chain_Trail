//! Shared HTTP client: per-host rate limiting, retries with backoff, JSON decoding.
//!
//! Free APIs rarely publish limits, so the defaults are conservative. Being polite keeps
//! them free for everyone.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::StatusCode;
use reqwest::header::RETRY_AFTER;
use serde::de::DeserializeOwned;
use tokio::sync::Mutex;
use tokio::time::{Instant, sleep, sleep_until};

use crate::error::{ProviderError, Result};

#[derive(Debug, Clone)]
pub struct HttpConfig {
    /// Minimum gap between requests to the same host.
    pub min_interval: Duration,
    /// Per-host overrides of `min_interval`.
    pub host_intervals: HashMap<String, Duration>,
    pub timeout: Duration,
    /// Per-host overrides of `timeout` (a source that computes some answers on demand).
    pub host_timeouts: HashMap<String, Duration>,
    /// Retries after the first attempt for retryable failures (5xx, network).
    pub max_retries: u32,
    /// Retries after "too many requests" (429): more than for other failures, because free
    /// sources limit over windows longer than a few seconds and waiting beats failing.
    pub max_rate_limit_retries: u32,
    pub initial_backoff: Duration,
    pub user_agent: String,
    /// API keys sent in a header to some hosts (the user's own, from Settings).
    pub keys: HostKeys,
    /// Per-host `min_interval` while a key is set for the host (a key raises its limits).
    pub keyed_intervals: HashMap<String, Duration>,
}

/// API keys sent to some hosts in a request header, changeable while the app runs (a key
/// saved in Settings applies at once). Clones share the keys. A key goes only to its own
/// host, only in its header; it is never part of a URL, an error or a log.
#[derive(Clone, Default)]
pub struct HostKeys(Arc<RwLock<HashMap<String, (&'static str, String)>>>);

impl std::fmt::Debug for HostKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hosts: Vec<String> = self.read().keys().cloned().collect();
        f.debug_struct("HostKeys").field("hosts", &hosts).finish()
    }
}

impl HostKeys {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<String, (&'static str, String)>> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Send `key` in `header` to `host` from now on; `None` (or empty) stops sending one.
    pub fn set(&self, host: &str, header: &'static str, key: Option<String>) {
        let mut map = self.0.write().unwrap_or_else(|e| e.into_inner());
        match key.filter(|k| !k.trim().is_empty()) {
            Some(k) => {
                map.insert(host.to_string(), (header, k.trim().to_string()));
            }
            None => {
                map.remove(host);
            }
        }
    }

    /// Whether a key is set for `host`.
    pub fn has(&self, host: &str) -> bool {
        self.read().contains_key(host)
    }

    fn get(&self, host: &str) -> Option<(&'static str, String)> {
        self.read().get(host).cloned()
    }
}

impl Default for HttpConfig {
    fn default() -> Self {
        HttpConfig {
            min_interval: Duration::from_millis(250),
            host_intervals: HashMap::new(),
            timeout: Duration::from_secs(30),
            host_timeouts: HashMap::new(),
            max_retries: 4,
            max_rate_limit_retries: 6,
            initial_backoff: Duration::from_millis(750),
            user_agent: format!("chaintrail/{}", env!("CARGO_PKG_VERSION")),
            keys: HostKeys::default(),
            keyed_intervals: HashMap::new(),
        }
    }
}

/// Something that can GET a URL and return its body: the shared [`HttpClient`], or recorded
/// responses in tests. Adapters that page through several endpoints take this, so their
/// request logic can be tested offline against saved real responses.
#[async_trait]
pub trait Transport: Send + Sync {
    /// GET `url` and return the body. `source_name` names the data source in errors.
    async fn get_text(&self, source_name: &str, url: &str) -> Result<String>;

    /// POST a JSON `body` to `url` (JSON-RPC) and return the response body.
    async fn post_json_text(&self, source_name: &str, url: &str, body: &str) -> Result<String> {
        let _ = (url, body);
        Err(ProviderError::Unsupported(format!("{source_name}: POST")))
    }

    /// POST a JSON `body` to `url` with `Authorization: Bearer <key>` (Alchemy, ADR-0023): the
    /// key never goes into the URL, and is removed from every error.
    async fn post_json_text_bearer(
        &self,
        source_name: &str,
        url: &str,
        body: &str,
        key: &str,
    ) -> Result<String> {
        let _ = (url, body, key);
        Err(ProviderError::Unsupported(format!("{source_name}: POST")))
    }
}

/// GET a URL through `transport` and decode JSON.
pub async fn get_json<T: DeserializeOwned>(
    transport: &dyn Transport,
    source_name: &str,
    url: &str,
) -> Result<T> {
    let body = transport.get_text(source_name, url).await?;
    decode_json(source_name, url, &body)
}

/// Decode a JSON body, reporting failures as a bad response from `source_name`.
pub fn decode_json<T: DeserializeOwned>(source_name: &str, url: &str, body: &str) -> Result<T> {
    serde_json::from_str(body).map_err(|e| ProviderError::BadResponse {
        source_name: source_name.to_string(),
        detail: format!("{e} (url: {url})"),
    })
}

#[async_trait]
impl Transport for HttpClient {
    async fn get_text(&self, source_name: &str, url: &str) -> Result<String> {
        HttpClient::get_text(self, source_name, url).await
    }

    async fn post_json_text(&self, source_name: &str, url: &str, body: &str) -> Result<String> {
        self.send(source_name, url, Some(body), None).await
    }

    async fn post_json_text_bearer(
        &self,
        source_name: &str,
        url: &str,
        body: &str,
        key: &str,
    ) -> Result<String> {
        self.send(source_name, url, Some(body), Some(key)).await
    }
}

/// Cheap to clone; clones share connection pool and rate-limit state.
#[derive(Clone)]
pub struct HttpClient {
    inner: reqwest::Client,
    config: Arc<HttpConfig>,
    hosts: Arc<Mutex<HashMap<String, HostPace>>>,
}

/// Longest extra gap a refusing host gets between requests.
const MAX_EXTRA_GAP: Duration = Duration::from_secs(5);
/// Longest wait before a retry after "too many requests".
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Request pacing for one host: when the next request may start, and the extra gap added
/// after the host said "too many requests" (doubled on each refusal, shrunk by a quarter on
/// each success), so a long trace slows down instead of being refused again and again.
#[derive(Debug, Clone, Copy)]
struct HostPace {
    next: Instant,
    extra: Duration,
}

impl HostPace {
    fn refused(&mut self, interval: Duration) {
        let step = interval.max(Duration::from_millis(100));
        self.extra = (self.extra * 2).max(step).min(MAX_EXTRA_GAP);
    }

    fn succeeded(&mut self) {
        self.extra = self.extra * 3 / 4;
        if self.extra < Duration::from_millis(10) {
            self.extra = Duration::ZERO;
        }
    }
}

impl HttpClient {
    pub fn new(config: HttpConfig) -> Result<Self> {
        let inner = reqwest::Client::builder()
            .user_agent(&config.user_agent)
            .timeout(config.timeout)
            .build()
            .map_err(|e| ProviderError::Unavailable {
                source_name: "http client".into(),
                detail: e.to_string(),
            })?;
        Ok(HttpClient {
            inner,
            config: Arc::new(config),
            hosts: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// GET a URL and decode JSON.
    pub async fn get_json<T: DeserializeOwned>(&self, source_name: &str, url: &str) -> Result<T> {
        let body = self.get_text(source_name, url).await?;
        decode_json(source_name, url, &body)
    }

    /// GET a URL and return the body, retrying transient failures.
    pub async fn get_text(&self, source_name: &str, url: &str) -> Result<String> {
        self.send(source_name, url, None, None).await
    }

    /// GET (no body) or POST a JSON body, with the host's pacing and retries; `bearer`: a key
    /// sent as `Authorization: Bearer <key>` (and removed from errors).
    async fn send(
        &self,
        source_name: &str,
        url: &str,
        body: Option<&str>,
        bearer: Option<&str>,
    ) -> Result<String> {
        let host = reqwest::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .ok_or_else(|| ProviderError::InvalidInput(format!("bad url: {url}")))?;

        let mut backoff = self.config.initial_backoff;
        let mut attempt = 0;
        loop {
            let key = self.config.keys.get(&host);
            self.wait_for_slot(&host).await;
            let mut request = match body {
                Some(b) => self
                    .inner
                    .post(url)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(b.to_string()),
                None => self.inner.get(url),
            };
            if let Some(t) = self.config.host_timeouts.get(&host) {
                request = request.timeout(*t);
            }
            if let Some((header, value)) = &key {
                request = request.header(*header, value.as_str());
            }
            if let Some(b) = bearer {
                request = request.bearer_auth(b);
            }
            let outcome = request.send().await;
            let retry_after = match outcome {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        self.pace(&host, |p, _| p.succeeded()).await;
                        return resp.text().await.map_err(|e| ProviderError::Unavailable {
                            source_name: source_name.to_string(),
                            detail: with_causes(&e),
                        });
                    }
                    let retry_after = parse_retry_after(&resp);
                    let limited = status == StatusCode::TOO_MANY_REQUESTS;
                    if limited {
                        self.pace(&host, |p, interval| p.refused(interval)).await;
                    }
                    let retries = if limited {
                        self.config.max_rate_limit_retries
                    } else {
                        self.config.max_retries
                    };
                    if !(limited || status.is_server_error()) || attempt >= retries {
                        let mut body = resp.text().await.unwrap_or_default();
                        let sent = key.as_ref().map(|(_, k)| k.as_str()).or(bearer);
                        if let Some(k) = sent.filter(|k| !k.is_empty()) {
                            body = body.replace(k, "<key>");
                            if status == StatusCode::UNAUTHORIZED {
                                body = format!("the saved API key was refused: {body}");
                            }
                        }
                        return Err(status_error(source_name, url, status, body));
                    }
                    tracing::debug!(%status, url, attempt, "retrying");
                    retry_after
                }
                Err(e) => {
                    if attempt >= self.config.max_retries {
                        return Err(ProviderError::Unavailable {
                            source_name: source_name.to_string(),
                            detail: with_causes(&e),
                        });
                    }
                    tracing::debug!(error = %e, url, attempt, "retrying after network error");
                    None
                }
            };
            sleep(retry_after.unwrap_or(backoff).min(MAX_BACKOFF)).await;
            backoff = backoff.saturating_mul(2).min(MAX_BACKOFF);
            attempt += 1;
        }
    }

    fn interval(&self, host: &str) -> Duration {
        if self.config.keys.has(host)
            && let Some(d) = self.config.keyed_intervals.get(host)
        {
            return *d;
        }
        self.config
            .host_intervals
            .get(host)
            .copied()
            .unwrap_or(self.config.min_interval)
    }

    /// The keys this client sends (shared with its clones and its config's other clients).
    pub fn keys(&self) -> &HostKeys {
        &self.config.keys
    }

    async fn pace(&self, host: &str, f: impl FnOnce(&mut HostPace, Duration)) {
        let interval = self.interval(host);
        let mut map = self.hosts.lock().await;
        let p = map.entry(host.to_string()).or_insert(HostPace {
            next: Instant::now(),
            extra: Duration::ZERO,
        });
        f(p, interval);
    }

    async fn wait_for_slot(&self, host: &str) {
        let interval = self.interval(host);
        let slot = {
            let mut map = self.hosts.lock().await;
            let now = Instant::now();
            let p = map.entry(host.to_string()).or_insert(HostPace {
                next: now,
                extra: Duration::ZERO,
            });
            let slot = p.next.max(now);
            p.next = slot + interval + p.extra;
            slot
        };
        sleep_until(slot).await;
    }
}

/// A transport error with its causes ("error sending request for url (…): … operation timed
/// out"): reqwest's own text says only that sending failed, not why.
fn with_causes(e: &reqwest::Error) -> String {
    let mut text = e.to_string();
    let mut cause = std::error::Error::source(e);
    while let Some(c) = cause {
        let more = c.to_string();
        if !text.contains(&more) {
            text.push_str(": ");
            text.push_str(&more);
        }
        cause = c.source();
    }
    text
}

fn parse_retry_after(resp: &reqwest::Response) -> Option<Duration> {
    let secs: u64 = resp
        .headers()
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    // Cap so one bad header cannot stall a trace: with a second source to fall back on,
    // waiting minutes on this one helps no one.
    Some(Duration::from_secs(secs.min(15)))
}

fn status_error(source_name: &str, url: &str, status: StatusCode, body: String) -> ProviderError {
    let body: String = body.chars().take(300).collect();
    match status {
        StatusCode::NOT_FOUND => ProviderError::NotFound(url.to_string()),
        StatusCode::TOO_MANY_REQUESTS => ProviderError::RateLimited(source_name.to_string()),
        s if s.is_server_error() => ProviderError::Unavailable {
            source_name: source_name.to_string(),
            detail: format!("HTTP {s}: {body}"),
        },
        s => ProviderError::Rejected {
            source_name: source_name.to_string(),
            status: s.as_u16(),
            body,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-request HTTP server on localhost that answers with the request it got.
    async fn echo_once(status: &'static str) -> (String, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let resp = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{req}",
                req.len()
            );
            s.write_all(resp.as_bytes()).await.unwrap();
        });
        (format!("http://{addr}/x"), h)
    }

    /// A host that accepts the connection and never answers: the error says it timed out, not
    /// only that sending failed (the accuracy gate could not tell why, 2026-12-11).
    #[tokio::test]
    async fn a_failed_request_says_why() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(s);
        });
        let http = HttpClient::new(HttpConfig {
            max_retries: 0,
            timeout: Duration::from_millis(300),
            ..HttpConfig::default()
        })
        .unwrap();
        let err = http
            .get_text("t", &format!("http://{addr}/x"))
            .await
            .unwrap_err()
            .to_string();
        h.abort();
        assert!(err.contains("error sending request"), "{err}");
        assert!(err.to_ascii_lowercase().contains("timed out"), "{err}");
    }

    #[tokio::test]
    async fn a_key_goes_only_to_its_host_in_its_header() {
        let config = HttpConfig {
            max_retries: 0,
            ..HttpConfig::default()
        };
        let keys = config.keys.clone();
        let http = HttpClient::new(config).unwrap();
        let (url, h) = echo_once("200 OK").await;
        let seen = http.get_text("t", &url).await.unwrap();
        h.await.unwrap();
        assert!(
            !seen.to_ascii_lowercase().contains("tron-pro-api-key"),
            "{seen}"
        );

        keys.set("127.0.0.1", "TRON-PRO-API-KEY", Some("k-123".into()));
        keys.set("example.invalid", "TRON-PRO-API-KEY", Some("other".into()));
        let (url, h) = echo_once("200 OK").await;
        let seen = http.get_text("t", &url).await.unwrap();
        h.await.unwrap();
        assert!(
            seen.to_ascii_lowercase()
                .contains("tron-pro-api-key: k-123"),
            "{seen}"
        );
        assert!(!seen.contains("other"));
        assert!(!url.contains("k-123"));

        // Refused: the error says so and never holds the key.
        let (url, h) = echo_once("401 Unauthorized").await;
        let err = http.get_text("t", &url).await.unwrap_err().to_string();
        h.await.unwrap();
        assert!(err.contains("the saved API key was refused"), "{err}");
        assert!(!err.contains("k-123"), "{err}");

        keys.set("127.0.0.1", "TRON-PRO-API-KEY", None);
        let (url, h) = echo_once("200 OK").await;
        let seen = http.get_text("t", &url).await.unwrap();
        h.await.unwrap();
        assert!(!seen.contains("k-123"));
    }

    #[test]
    fn a_keyed_host_has_its_own_pace() {
        let mut config = HttpConfig::default();
        config
            .host_intervals
            .insert("h".into(), Duration::from_millis(500));
        config
            .keyed_intervals
            .insert("h".into(), Duration::from_millis(100));
        let keys = config.keys.clone();
        let http = HttpClient::new(config).unwrap();
        assert_eq!(http.interval("h"), Duration::from_millis(500));
        keys.set("h", "X-Key", Some("k".into()));
        assert_eq!(http.interval("h"), Duration::from_millis(100));
        assert!(!format!("{keys:?}").contains("\"k\""));
    }

    #[test]
    fn a_refusing_host_is_slowed_down_then_recovers() {
        let mut p = HostPace {
            next: Instant::now(),
            extra: Duration::ZERO,
        };
        let interval = Duration::from_millis(200);
        p.refused(interval);
        assert_eq!(p.extra, interval);
        p.refused(interval);
        assert_eq!(p.extra, interval * 2);
        for _ in 0..10 {
            p.refused(interval);
        }
        assert_eq!(p.extra, MAX_EXTRA_GAP);
        for _ in 0..40 {
            p.succeeded();
        }
        assert_eq!(p.extra, Duration::ZERO);
    }
}
