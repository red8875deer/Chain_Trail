//! The short-trace set (ADR-0035): its manifests and recordings, shared by the offline test
//! (`short_traces.rs`), the live gate (`short_traces_live.rs`) and the sampler that makes
//! them (`examples/short_traces.rs`).
//!
//! `tests/short_traces/<chain>/manifest.json` lists the traces admitted and every candidate
//! considered (admitted or not, with the reason); each trace is one gzip-compressed JSON file
//! holding its seed, settings, what it read (the recording) and the report it produced live.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use ct_trace::account::testing::{AccountRecording, AccountReplay};
use ct_trace::account::{AccountSeed, AccountTraceConfig, AccountTraceReport, trace_account};
use ct_trace::testing::{Recording, Replay};
use ct_trace::{LeadKind, NoLabels, Seed, StopReason, TraceConfig, TraceReport, trace_bitcoin};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The sets, as directory names: the sampled set of each chain and the scenario sets (A.10,
/// A.14).
pub const SETS: [&str; 9] = [
    "bitcoin",
    "ethereum",
    "tron",
    "bitcoin-scenarios",
    "ethereum-scenarios",
    "arbitrum-scenarios",
    "optimism-scenarios",
    "base-scenarios",
    "tron-scenarios",
];

/// The set may not grow past this (compressed files and manifests together).
pub const MAX_BYTES: u64 = 40 * 1024 * 1024;

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/short_traces")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub chain: String,
    /// The block range seeds are sampled from (inclusive), fixed at the first run.
    pub heights: [u64; 2],
    /// Blocks between a seed's block and the block its trace runs as of.
    pub window: u64,
    pub traces: Vec<Entry>,
    /// Every candidate considered, in the sampler's order.
    pub candidates: Vec<Candidate>,
    /// Recordings taken out of the set (their facts can no longer be checked), with why.
    #[serde(default)]
    pub retired: Vec<Retired>,
    /// The commits of the sampler runs that made the set (one per run).
    #[serde(default)]
    pub made_with: Vec<String>,
    /// Reports replaced after an engine fix changed what a recording replays to (A.7): the
    /// recording, and so every fact the gate checks, is unchanged; only the stored report is
    /// the fixed engine's. Each says which fix and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refreshed: Vec<Refreshed>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Refreshed {
    pub id: String,
    /// The commit whose engine made the stored report.
    pub commit: String,
    pub date: String,
    /// The engine change that explains the difference.
    pub why: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// `<number>-<stratum>-<direction>`, also the file's name.
    pub id: String,
    pub stratum: String,
    pub direction: String,
    /// The seed transaction's block.
    pub block: u64,
    /// The block the trace runs as of (its recorded tip).
    pub as_of: u64,
    /// SHA-256 of the compressed file.
    pub sha256: String,
    /// Seconds the live check took when it was admitted.
    pub check_secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub block: u64,
    pub tx: String,
    pub stratum: String,
    pub direction: String,
    /// The trace's id when admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admitted: Option<String>,
    /// Why it was not admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Retired {
    pub id: String,
    pub reason: String,
    pub date: String,
}

/// One trace of the set. Written with its `kind` first; read field by field after it (see
/// the `Deserialize` impl).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)] // read one at a time
pub enum Trace {
    Bitcoin {
        seed: Seed,
        config: TraceConfig,
        recording: Recording,
        report: TraceReport,
    },
    Account {
        seed: AccountSeed,
        config: AccountTraceConfig,
        recording: AccountRecording,
        report: AccountTraceReport,
    },
}

/// Read with `kind` first, each later field as its own type: serde's buffer for tagged enums
/// (what the derived impl uses) cannot hold the u128 numbers reports carry.
impl<'de> Deserialize<'de> for Trace {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{Error, MapAccess, Visitor};

        struct V;

        fn take<T, E: Error>(x: Option<T>, field: &'static str) -> Result<T, E> {
            x.ok_or_else(|| E::missing_field(field))
        }

        impl<'de> Visitor<'de> for V {
            type Value = Trace;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a short trace, its kind first")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Trace, A::Error> {
                if m.next_key::<String>()?.as_deref() != Some("kind") {
                    return Err(A::Error::custom("a short trace must give its kind first"));
                }
                match m.next_value::<String>()?.as_str() {
                    "bitcoin" => {
                        let (mut seed, mut config, mut recording, mut report) =
                            (None, None, None, None);
                        while let Some(k) = m.next_key::<String>()? {
                            match k.as_str() {
                                "seed" => seed = Some(m.next_value::<Seed>()?),
                                "config" => config = Some(m.next_value::<TraceConfig>()?),
                                "recording" => recording = Some(m.next_value::<Recording>()?),
                                "report" => report = Some(m.next_value::<TraceReport>()?),
                                other => return Err(A::Error::unknown_field(other, FIELDS)),
                            }
                        }
                        Ok(Trace::Bitcoin {
                            seed: take(seed, "seed")?,
                            config: take(config, "config")?,
                            recording: take(recording, "recording")?,
                            report: take(report, "report")?,
                        })
                    }
                    "account" => {
                        let (mut seed, mut config, mut recording, mut report) =
                            (None, None, None, None);
                        while let Some(k) = m.next_key::<String>()? {
                            match k.as_str() {
                                "seed" => seed = Some(m.next_value::<AccountSeed>()?),
                                "config" => config = Some(m.next_value::<AccountTraceConfig>()?),
                                "recording" => {
                                    recording = Some(m.next_value::<AccountRecording>()?)
                                }
                                "report" => report = Some(m.next_value::<AccountTraceReport>()?),
                                other => return Err(A::Error::unknown_field(other, FIELDS)),
                            }
                        }
                        Ok(Trace::Account {
                            seed: take(seed, "seed")?,
                            config: take(config, "config")?,
                            recording: take(recording, "recording")?,
                            report: take(report, "report")?,
                        })
                    }
                    other => Err(A::Error::unknown_variant(other, &["bitcoin", "account"])),
                }
            }
        }

        const FIELDS: &[&str] = &["kind", "seed", "config", "recording", "report"];
        d.deserialize_map(V)
    }
}

pub fn manifest_path(chain: &str) -> PathBuf {
    root().join(chain).join("manifest.json")
}

pub fn load_manifest(chain: &str) -> Option<Manifest> {
    let text = std::fs::read_to_string(manifest_path(chain)).ok()?;
    Some(serde_json::from_str(&text).expect("a readable manifest"))
}

pub fn save_manifest(m: &Manifest) {
    let path = manifest_path(&m.chain);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut text = serde_json::to_string_pretty(m).unwrap();
    text.push('\n');
    std::fs::write(path, text).unwrap();
}

pub fn trace_path(chain: &str, id: &str) -> PathBuf {
    root().join(chain).join(format!("{id}.json.gz"))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Write a trace compressed; returns the file's SHA-256.
pub fn write_trace(path: &Path, t: &Trace) -> String {
    let json = serde_json::to_vec(t).unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    gz.write_all(&json).unwrap();
    let bytes = gz.finish().unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, &bytes).unwrap();
    sha256_hex(&bytes)
}

/// Read a trace, refusing a file whose SHA-256 is not the manifest's.
pub fn read_trace(chain: &str, e: &Entry) -> Result<Trace, String> {
    let path = trace_path(chain, &e.id);
    let bytes = std::fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let sha = sha256_hex(&bytes);
    if sha != e.sha256 {
        return Err(format!("{}: SHA-256 {sha}, manifest {}", e.id, e.sha256));
    }
    let mut json = Vec::new();
    flate2::read::GzDecoder::new(&bytes[..])
        .read_to_end(&mut json)
        .map_err(|err| format!("{}: {err}", e.id))?;
    serde_json::from_slice(&json).map_err(|err| format!("{}: {err}", e.id))
}

/// Replay a trace from its recording alone and compare with the report it produced live:
/// every request must be served from the recording, and the report must be the same.
pub async fn replay(t: &Trace) -> Result<(), String> {
    let r = replayed(t).await?;
    match (t, &r) {
        (Trace::Bitcoin { report: a, .. }, Trace::Bitcoin { report: b, .. }) => same(a, b),
        (Trace::Account { report: a, .. }, Trace::Account { report: b, .. }) => same(a, b),
        _ => unreachable!("a replay keeps its kind"),
    }
}

/// The trace with the report today's engine gives from its recording alone (every request
/// must be served from the recording).
pub async fn replayed(t: &Trace) -> Result<Trace, String> {
    match t {
        Trace::Bitcoin {
            seed,
            config,
            recording,
            ..
        } => {
            let p = Replay::new(recording.clone());
            let r = trace_bitcoin(&p, &NoLabels, seed.clone(), config.clone(), &mut |_| {})
                .await
                .map_err(|e| format!("the replay failed: {e}"))?;
            if !p.misses().is_empty() {
                return Err(format!("the recording lacks {:?}", p.misses()));
            }
            Ok(Trace::Bitcoin {
                seed: seed.clone(),
                config: config.clone(),
                recording: recording.clone(),
                report: r,
            })
        }
        Trace::Account {
            seed,
            config,
            recording,
            ..
        } => {
            let p = AccountReplay::new(recording.clone());
            let r = trace_account(
                &p,
                &p.labels(&NoLabels),
                seed.clone(),
                config.clone(),
                &mut |_| {},
            )
            .await
            .map_err(|e| format!("the replay failed: {e}"))?;
            if !p.misses().is_empty() {
                return Err(format!("the recording lacks {:?}", p.misses()));
            }
            Ok(Trace::Account {
                seed: seed.clone(),
                config: config.clone(),
                recording: recording.clone(),
                report: r,
            })
        }
    }
}

/// The first place two reports differ, if any.
pub fn same<T: Serialize>(live: &T, replayed: &T) -> Result<(), String> {
    let a = serde_json::to_value(live).unwrap();
    let b = serde_json::to_value(replayed).unwrap();
    match first_difference(&a, &b, String::new()) {
        None => Ok(()),
        Some(d) => Err(format!("the replayed report differs at {d}")),
    }
}

fn first_difference(a: &serde_json::Value, b: &serde_json::Value, at: String) -> Option<String> {
    use serde_json::Value;
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                let (p, q) = (x.get(k), y.get(k));
                let d = match (p, q) {
                    (Some(p), Some(q)) => first_difference(p, q, format!("{at}.{k}")),
                    _ => Some(format!("{at}.{k} (present in one only)")),
                };
                if d.is_some() {
                    return d;
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{at} ({} entries, {} replayed)", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (p, q))| first_difference(p, q, format!("{at}[{i}]")))
        }
        _ if a == b => None,
        _ => Some(format!("{at}: {a} live, {b} replayed")),
    }
}

/// Leads that stopped because data could not be read.
pub fn data_errors(t: &Trace) -> Vec<String> {
    let kinds: Vec<&LeadKind> = match t {
        Trace::Bitcoin { report, .. } => report.leads.iter().map(|l| &l.kind).collect(),
        Trace::Account { report, .. } => report.leads.iter().map(|l| &l.kind).collect(),
    };
    kinds
        .into_iter()
        .filter_map(|k| match k {
            LeadKind::Unexplored {
                stop: StopReason::Error(e),
            } => Some(e.clone()),
            _ => None,
        })
        .collect()
}

/// Leads + fees + small branches = the seed amount (in seed units; on account chains plus
/// what the outflows needed that the histories did not show, and not under Poison, whose
/// amounts are upper bounds).
pub fn balances(t: &Trace) -> bool {
    match t {
        Trace::Bitcoin { report, .. } => report.accounted() == report.seed_amount,
        Trace::Account { report, .. } => {
            !report.config.rule.conserves()
                || report.accounted() == report.seed_amount + report.stats.over_allocated
        }
    }
}
