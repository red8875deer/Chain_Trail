//! What the live Bitcoin checks of the accuracy gate share (ADR-0035 A.9): the hosts asked
//! gently and patiently, a host that stops answering left to rest, and the pause before a
//! recording's second attempt.

use std::time::Duration;

/// Pause before the second attempt, so a host's passing trouble can pass. 90 s was too short
/// on GitHub's runners (2026-12-11): mempool.space left the same address lookups unanswered
/// before and after it.
pub const PAUSE: Duration = Duration::from_secs(300);

/// How long a host rests after a request to it got no answer on any try: it is not asked
/// while it rests (the facts it would have checked stay unverified until the second attempt).
/// On 2026-12-12 two parts of the short traces reached the 200-minute limit. In one, mempool.space
/// left 24 of a trace's 50 address lookups unanswered, and each was still sent six times, about
/// five minutes a lookup, so that trace took almost two hours; in the other, three lookups went
/// unanswered and then nothing was printed for almost three hours.
pub const REST: Duration = Duration::from_secs(600);

/// The Bitcoin hosts, asked more gently and more patiently than the app asks them: on GitHub's
/// runners, under the gate's load, mempool.space left some address lookups unanswered (five
/// tries each, by the time taken each running into the 30 s timeout), while a fresh runner asking
/// slowly got every one of them in under a second (2026-12-11); blockstream.info rate-limited the
/// golden recordings' check, asked at the app's pace (2026-12-12). Half the app's pace (a quarter
/// for mempool.space, see [`REST`]), longer to answer, one more try, and a rest for a host that
/// stops answering; the facts and the rule that checks them are the same.
pub fn bitcoin_http() -> ct_providers::HttpClient {
    let mut config = ct_providers::public_http_config();
    for (host, gap) in [("mempool.space", 1000), ("blockstream.info", 500)] {
        config
            .host_intervals
            .insert(host.to_string(), Duration::from_millis(gap));
        config
            .host_timeouts
            .insert(host.to_string(), Duration::from_secs(45));
    }
    config.max_retries = 5;
    config.unreachable_rest = Some(REST);
    ct_providers::HttpClient::new(config).unwrap()
}

/// How long to wait before the second attempt: [`PAUSE`], or longer while a host still rests,
/// so that the second attempt asks every host again.
pub async fn pause(http: &ct_providers::HttpClient) -> Duration {
    PAUSE.max(http.longest_rest().await)
}
