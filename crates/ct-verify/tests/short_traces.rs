//! The short-trace set offline (ADR-0035 A.7), on every push: each recording replays through
//! the engine from its recording alone (every request served from it) to the report it gave
//! live, its accounting balances, and the manifest accounts for every candidate considered.
//! The live check of its facts is `short_traces_live.rs`.

mod short;

use std::collections::BTreeSet;

#[tokio::test]
async fn every_short_trace_replays_to_its_live_report() {
    let mut failures = Vec::new();
    let mut traces = 0;
    for chain in short::SETS {
        let Some(m) = short::load_manifest(chain) else {
            failures.push(format!("{chain}: no manifest"));
            continue;
        };
        assert_eq!(m.chain, chain);
        for e in &m.traces {
            traces += 1;
            let t = match short::read_trace(chain, e) {
                Ok(t) => t,
                Err(err) => {
                    failures.push(err);
                    continue;
                }
            };
            if let Err(err) = short::replay(&t).await {
                failures.push(format!("{chain} {}: {err}", e.id));
            }
            if !short::balances(&t) {
                failures.push(format!("{chain} {}: the accounting does not balance", e.id));
            }
            if let Some(err) = short::data_errors(&t).first() {
                failures.push(format!(
                    "{chain} {}: a lead stopped on a data error: {err}",
                    e.id
                ));
            }
            let as_of = match &t {
                short::Trace::Bitcoin {
                    config, recording, ..
                } => (config.as_of_height, recording.tip_height),
                short::Trace::Account {
                    config, recording, ..
                } => (config.as_of_height, recording.tip_height),
            };
            if as_of != (Some(e.as_of), Some(e.as_of)) || e.as_of != e.block + m.window {
                failures.push(format!(
                    "{chain} {}: not frozen at its block + window",
                    e.id
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(traces > 0);
}

/// Every trace in the set was admitted from a listed candidate, every admitted candidate is
/// in the set, every other candidate says why it was left out, and no candidate was
/// considered twice (A.5: the selection can be audited).
#[test]
fn the_manifests_account_for_every_candidate() {
    for chain in short::SETS {
        let Some(m) = short::load_manifest(chain) else {
            continue;
        };
        let ids: BTreeSet<&str> = m.traces.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids.len(), m.traces.len(), "{chain}: an id twice");
        let admitted: BTreeSet<&str> = m
            .candidates
            .iter()
            .filter_map(|c| c.admitted.as_deref())
            .collect();
        assert_eq!(
            ids, admitted,
            "{chain}: traces and admitted candidates differ"
        );
        let mut seen = BTreeSet::new();
        for c in &m.candidates {
            assert!(
                c.admitted.is_some() != c.reason.is_some(),
                "{chain} {}: admitted, or a reason, exactly one",
                c.tx
            );
            assert!(
                !c.reason
                    .as_deref()
                    .unwrap_or("")
                    .starts_with("stopped the sampler"),
                "{chain} {}: a candidate stopped the sampler; investigate it before the set is used",
                c.tx
            );
            assert!(
                seen.insert((&c.tx, &c.stratum, &c.direction)),
                "{chain} {}: considered twice",
                c.tx
            );
            assert!(
                (m.heights[0]..=m.heights[1]).contains(&c.block),
                "{chain} {}: outside the sampled range",
                c.tx
            );
        }
        for r in &m.refreshed {
            assert!(
                ids.contains(r.id.as_str()),
                "{chain} {}: a replaced report of no trace in the set",
                r.id
            );
            assert!(
                !r.why.trim().is_empty() && !r.commit.is_empty(),
                "{chain} {}: a replaced report must name its commit and the engine change",
                r.id
            );
        }
    }
}

/// The set stays small enough to keep in the repository (A.12).
#[test]
fn the_set_fits_its_size_budget() {
    let mut bytes = 0;
    for chain in short::SETS {
        let Ok(dir) = std::fs::read_dir(short::root().join(chain)) else {
            continue;
        };
        for f in dir.flatten() {
            bytes += f.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    assert!(
        bytes <= short::MAX_BYTES,
        "the short-trace set is {bytes} bytes, over {}",
        short::MAX_BYTES
    );
}
