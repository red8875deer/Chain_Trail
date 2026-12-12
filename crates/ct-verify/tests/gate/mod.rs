//! What the live Bitcoin checks of the accuracy gate share (ADR-0035 A.9): the hosts asked
//! gently and patiently, and the pause before a recording's second attempt.

use std::time::Duration;

/// Pause before the second attempt, so a host's passing trouble can pass. 90 s was too short
/// on GitHub's runners (2026-12-11): mempool.space left the same address lookups unanswered
/// before and after it.
pub const PAUSE: Duration = Duration::from_secs(300);

/// The Bitcoin hosts, asked more gently and more patiently than the app asks them: on GitHub's
/// runners, under the gate's load, mempool.space left some address lookups unanswered (five
/// tries each, by the time taken each running into the 30 s timeout), while a fresh runner asking
/// slowly got every one of them in under a second (2026-12-11); blockstream.info rate-limited the
/// golden recordings' check, asked at the app's pace (2026-12-12). Half the app's pace, longer to
/// answer and one more try; the facts and the rule that checks them are the same.
pub fn bitcoin_http() -> ct_providers::HttpClient {
    let mut config = ct_providers::public_http_config();
    for host in ["mempool.space", "blockstream.info"] {
        config
            .host_intervals
            .insert(host.to_string(), Duration::from_millis(500));
        config
            .host_timeouts
            .insert(host.to_string(), Duration::from_secs(45));
    }
    config.max_retries = 5;
    ct_providers::HttpClient::new(config).unwrap()
}
