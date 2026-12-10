//! Case files: an investigation kept on this computer, with the traces saved into it and the
//! investigator's notes (ADR-0013).
//!
//! Each case is a folder in the cases folder (`<app data>/cases/<case id>/`):
//!
//! - `case.json`: title, notes, a summary of every saved trace and the notes on addresses and
//!   transactions. Rewritten atomically; the previous version is kept as `case.json.bak`.
//! - `traces/<trace id>.json`: one saved trace exactly as the engine produced it (the request,
//!   the result with its data record, and what was on screen). Written once.
//! - `traces/<trace id>.evidence.json`: the facts that trace read, for "Verify facts"
//!   (ADR-0016), when the app still held them when the trace was saved. Written once.
//!
//! - `workspace.json`: where the investigator was in the case (the saved trace last opened and
//!   what was on screen), so the case can be resumed (ADR-0036). UI state only: never read by
//!   the trace engine, not part of an export, and safe to lose.
//!
//! - `activity.jsonl`: the case's activity log, with what each edit replaced (`activity`).
//!
//! `case.json` also holds the findings and bookmarks (ADR-0036, `memory`).
//!
//! Every change holds the case's lock file, so two windows (or the app and `chaintrail serve`)
//! never lose each other's changes. An edit of a note says what text it replaces and is
//! refused when that text changed meanwhile ([`ErrorKind::Conflict`]): nothing is overwritten
//! unseen. A saved trace is a record of what was found then; it is never re-run in place.

use std::path::{Path, PathBuf};

use ct_core::{Address, Chain};
use ct_providers::account::normalize_tx_hash;
use ct_providers::bitcoin::normalize_txid;
use ct_trace::Direction;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ErrorKind, Result, ServiceError};
use crate::fsutil::{FileLock, write_atomic};
use crate::views::{AccountTraceRequest, AccountTraceView, TraceRequest, TraceView};

mod activity;
mod memory;
mod search;
pub use activity::*;
pub use memory::*;
pub use search::*;

/// `format` of `case.json`.
pub const CASE_FORMAT: &str = "chaintrail-case";
/// `format` of a saved trace file.
pub const TRACE_FORMAT: &str = "chaintrail-case-trace";
/// `format` of an exported case (one file with the case and all its traces).
pub const EXPORT_FORMAT: &str = "chaintrail-case-export";
/// `format` of `workspace.json`.
pub const WORKSPACE_FORMAT: &str = "chaintrail-case-workspace";
/// Version of saved trace and workspace files. A file with a higher version was written by a
/// newer ChainTrail and is not read (or changed).
pub const FORMAT_VERSION: u32 = 1;
/// Version of `case.json` and of exports: 2 added findings and bookmarks (ADR-0036). An older
/// ChainTrail would drop them when it rewrote the case, so it refuses the file instead.
pub const CASE_VERSION: u32 = 2;

/// Longest case or trace title (characters).
pub const MAX_TITLE: usize = 200;
/// Longest case notes (characters).
pub const MAX_CASE_NOTES: usize = 200_000;
/// Longest note on a saved trace (characters).
pub const MAX_TRACE_NOTE: usize = 50_000;
/// Longest note on an address or transaction (characters).
pub const MAX_ANNOTATION: usize = 10_000;
/// Most traces in one case.
pub const MAX_TRACES: usize = 500;
/// Most notes on addresses and transactions in one case.
pub const MAX_ANNOTATIONS: usize = 20_000;
/// Largest saved screen state (bytes of JSON).
pub const MAX_VIEW_STATE: usize = 256 * 1024;

/// Which trace engine made a saved trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceKind {
    /// `btc_trace`: a [`TraceRequest`] and a [`TraceView`].
    Bitcoin,
    /// `account_trace` (Ethereum, Tron): an [`AccountTraceRequest`] and an [`AccountTraceView`].
    Account,
}

/// `case.json`: the case without its traces' contents. This is also what the UI gets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseFile {
    pub format: String,
    pub version: u32,
    /// Folder name: `YYYY-MM-DD-xxxxxx` (lowercase letters, digits and `-`).
    pub id: String,
    pub title: String,
    pub notes: String,
    pub created_at: u64,
    pub updated_at: u64,
    /// Number of the next saved trace (`t<n>`); numbers are never reused in a case.
    pub next_trace: u32,
    /// In the order they were saved.
    pub traces: Vec<CaseTraceEntry>,
    /// Notes on addresses and transactions, in the order they were first written.
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// Number of the next finding (`f<n>`); never reused.
    #[serde(default = "one")]
    pub next_finding: u32,
    /// Structured findings, in the order they were added (ADR-0036).
    #[serde(default)]
    pub findings: Vec<Finding>,
    /// Number of the next bookmark (`b<n>`); never reused.
    #[serde(default = "one")]
    pub next_bookmark: u32,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
}

fn one() -> u32 {
    1
}

/// A saved trace as the case lists it: enough to tell traces apart without opening them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseTraceEntry {
    /// `t1`, `t2`, …: the file `traces/<id>.json`.
    pub id: String,
    pub kind: TraceKind,
    pub title: String,
    pub note: String,
    /// When it was saved into the case (the trace itself ran at `generated_at`).
    pub saved_at: u64,
    pub chain: Chain,
    pub direction: Direction,
    /// The report's seed ("txid:vout", "hash → address (USDT)").
    pub seed: String,
    /// Traced amount in base units of `symbol` (a decimal string).
    pub seed_amount: String,
    pub symbol: String,
    pub decimals: u8,
    pub leads: usize,
    pub endpoints: usize,
    /// Stopped early or branches lost to data errors (the trace shows which).
    pub partial: bool,
    pub generated_at: u64,
    /// From the trace's data record (absent in traces made before it existed).
    pub tip_height: Option<u64>,
    pub label_digest: Option<String>,
    pub app_version: Option<String>,
    /// The trail of earlier traces this one continues ("first > … > previous").
    pub continued_from: Option<String>,
    /// The request that made it (as in the trace file), to run it again from the list.
    pub request: Value,
}

/// What a note is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationTarget {
    Address,
    Transaction,
}

/// The investigator's note on an address or a transaction. It is their own text, shown as
/// theirs: never a label and never used by the trace engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Annotation {
    pub chain: Chain,
    pub target: AnnotationTarget,
    /// The address or transaction id, normalised as trace reports write it.
    pub item: String,
    pub note: String,
    pub updated_at: u64,
}

/// `traces/<id>.json`: one saved trace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedTrace {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub kind: TraceKind,
    pub saved_at: u64,
    /// The request that made it (`btc_trace` or `account_trace`), to run it again.
    pub request: Value,
    /// The result as the engine returned it, with its data record.
    pub view: Value,
    /// What was on screen (selected lead, hidden flows, open groups): the UI's own record.
    #[serde(default)]
    pub view_state: Option<Value>,
}

/// One case in a single file, to move it to another computer or keep it with other records.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseExport {
    pub format: String,
    pub version: u32,
    pub exported_at: u64,
    pub app_version: String,
    pub case: CaseFile,
    pub traces: Vec<SavedTrace>,
    /// The facts each saved trace read, by trace id, as the evidence file's text kept
    /// verbatim (a JSON value would round amounts above 64 bits). Traces saved before they
    /// were kept have none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub evidence: std::collections::BTreeMap<String, String>,
}

/// A case as the list of cases shows it.
#[derive(Debug, Clone, Serialize)]
pub struct CaseSummary {
    pub id: String,
    pub title: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub traces: usize,
    pub annotations: usize,
    pub findings: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CaseListView {
    /// Most recently changed first.
    pub cases: Vec<CaseSummary>,
    /// Case folders that could not be read (damaged, or written by a newer version): listed
    /// so a case never disappears without a word.
    pub problems: Vec<String>,
    /// Where the cases are kept.
    pub folder: String,
}

// ---- Requests --------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct CaseIdRequest {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseCreateRequest {
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Change a case's title or notes. `previous_notes`: the notes the editor started from; the
/// change is refused if the stored notes differ (changed in another window).
#[derive(Debug, Clone, Deserialize)]
pub struct CaseUpdateRequest {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub previous_notes: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseAddTraceRequest {
    pub id: String,
    pub kind: TraceKind,
    pub request: Value,
    pub view: Value,
    #[serde(default)]
    pub view_state: Option<Value>,
    /// Defaults to "Forward/Backward from <seed>".
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseTraceRequest {
    pub id: String,
    pub trace: String,
}

/// Change a saved trace's title, note or screen state (never its result).
#[derive(Debug, Clone, Deserialize)]
pub struct CaseUpdateTraceRequest {
    pub id: String,
    pub trace: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub previous_note: Option<String>,
    #[serde(default)]
    pub view_state: Option<Value>,
}

/// Write (or, with an empty note, remove) a note on an address or transaction.
#[derive(Debug, Clone, Deserialize)]
pub struct CaseAnnotateRequest {
    pub id: String,
    pub chain: Chain,
    pub target: AnnotationTarget,
    pub item: String,
    pub note: String,
    /// The note the editor started from ("" for a new one); refused if the stored one differs.
    #[serde(default)]
    pub previous: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseImportRequest {
    pub bundle: Value,
}

/// Where the investigator was in a case: `workspace.json` (ADR-0036). What the UI had on
/// screen, kept so the case can be resumed; never read by the trace engine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaseWorkspace {
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: u32,
    /// When it was last written (0: never).
    #[serde(default)]
    pub updated_at: u64,
    /// The saved trace last opened, if it is still in the case.
    #[serde(default)]
    pub last_trace: Option<String>,
    /// What was on screen in that trace (the UI's own record, like a saved trace's).
    #[serde(default)]
    pub view_state: Option<Value>,
}

/// Remember the saved trace open in a case and what is on screen in it.
#[derive(Debug, Clone, Deserialize)]
pub struct CaseWorkspaceRequest {
    pub id: String,
    pub last_trace: String,
    #[serde(default)]
    pub view_state: Option<Value>,
}

/// A saved trace with the case's entry for it.
#[derive(Debug, Clone, Serialize)]
pub struct CaseTraceView {
    pub case_id: String,
    pub case_title: String,
    pub entry: CaseTraceEntry,
    pub request: Value,
    pub view: Value,
    pub view_state: Option<Value>,
}

// ---- The store -------------------------------------------------------------------------

/// The cases folder.
#[derive(Debug, Clone)]
pub struct CaseStore {
    dir: PathBuf,
}

/// Seconds since 1970 (tests set their own clock through the requests' results only).
fn now() -> u64 {
    crate::now_secs()
}

fn conflict(what: &str) -> ServiceError {
    ServiceError::new(
        ErrorKind::Conflict,
        format!(
            "The {what} changed in another window since you opened it, so your change was not saved. Reload to see the other change (copy your text first)."
        ),
    )
}

/// Bounded plain text: no control characters other than tab and line breaks (and none at all
/// in a title). Returned with line breaks as `\n`.
fn check_text(what: &str, s: &str, max: usize, multiline: bool) -> Result<String> {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    if s.chars().count() > max {
        return Err(ServiceError::invalid(format!(
            "The {what} is too long (at most {max} characters)."
        )));
    }
    let bad = s.chars().any(|c| {
        (c.is_control() && !(multiline && (c == '\n' || c == '\t')))
            || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    });
    if bad {
        return Err(ServiceError::invalid(format!(
            "The {what} contains control or text-direction characters; remove them."
        )));
    }
    Ok(s)
}

fn check_title(what: &str, s: &str) -> Result<String> {
    let t = check_text(what, s.trim(), MAX_TITLE, false)?;
    if t.is_empty() {
        return Err(ServiceError::invalid(format!("Give the {what} a name.")));
    }
    Ok(t)
}

/// Case ids are folder names: refuse anything else (no `..`, no separators).
fn check_case_id(id: &str) -> Result<&str> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(id)
    } else {
        Err(ServiceError::invalid(format!("not a case id: {id:?}")))
    }
}

fn check_trace_id(id: &str) -> Result<&str> {
    let ok = id.len() >= 2
        && id.len() <= 10
        && id.starts_with('t')
        && id[1..].bytes().all(|b| b.is_ascii_digit())
        && !id[1..].starts_with('0');
    if ok {
        Ok(id)
    } else {
        Err(ServiceError::invalid(format!(
            "not a saved trace id: {id:?}"
        )))
    }
}

fn not_found(id: &str) -> ServiceError {
    ServiceError::new(
        ErrorKind::NotFound,
        format!("There is no case {id} on this computer (it may have been deleted)."),
    )
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, format: &str) -> Result<T> {
    let bytes = std::fs::read(path)?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|e| ServiceError::internal(format!("{} is damaged ({e})", path.display())))?;
    check_format(&value, format, &path.display().to_string())?;
    T::deserialize(&value)
        .map_err(|e| ServiceError::internal(format!("{} is damaged ({e})", path.display())))
}

/// The file says what it is, and a version this ChainTrail can read.
fn check_format(value: &Value, format: &str, name: &str) -> Result<()> {
    let f = value.get("format").and_then(Value::as_str);
    if f != Some(format) {
        return Err(ServiceError::invalid(format!(
            "{name} is not a ChainTrail {} file",
            match format {
                CASE_FORMAT => "case",
                TRACE_FORMAT => "saved trace",
                WORKSPACE_FORMAT => "case workspace",
                _ => "case export",
            }
        )));
    }
    let v = value.get("version").and_then(Value::as_u64).unwrap_or(0);
    let max = match format {
        CASE_FORMAT | EXPORT_FORMAT => CASE_VERSION,
        _ => FORMAT_VERSION,
    };
    if v > u64::from(max) {
        return Err(ServiceError::invalid(format!(
            "{name} was written by a newer version of ChainTrail (format version {v}); update ChainTrail to open it"
        )));
    }
    Ok(())
}

/// Checks a trace before it is saved: the request and the result read as the engine's own,
/// and the result is the trace the request asks for. Returns the entry the case lists.
fn summarize(id: String, kind: TraceKind, request: &Value, view: &Value) -> Result<CaseTraceEntry> {
    let bad = |what: &str, e: serde_json::Error| {
        ServiceError::invalid(format!("not a ChainTrail trace {what}: {e}"))
    };
    let entry = |chain,
                 direction,
                 seed: String,
                 seed_amount: String,
                 symbol: String,
                 decimals,
                 leads: Vec<(bool, bool)>,
                 generated_at,
                 data: Option<&crate::views::TraceData>,
                 continued_from: Option<String>| CaseTraceEntry {
        id,
        kind,
        title: String::new(),
        note: String::new(),
        saved_at: now(),
        chain,
        direction,
        seed,
        seed_amount,
        symbol,
        decimals,
        endpoints: leads.iter().filter(|(e, _)| *e).count(),
        partial: leads.iter().any(|(_, p)| *p),
        leads: leads.len(),
        generated_at,
        tip_height: data.and_then(|d| d.tip_height),
        label_digest: data.map(|d| d.labels.digest.clone()),
        app_version: data.map(|d| d.app_version.clone()),
        continued_from,
        request: request.clone(),
    };
    use ct_trace::{LeadKind, StopReason};
    let lead = |k: &LeadKind| {
        (
            matches!(k, LeadKind::Endpoint),
            matches!(
                k,
                LeadKind::Unexplored {
                    stop: StopReason::Stopped | StopReason::Error(_)
                }
            ),
        )
    };
    match kind {
        TraceKind::Bitcoin => {
            let req = TraceRequest::deserialize(request).map_err(|e| bad("request", e))?;
            let v = TraceView::deserialize(view).map_err(|e| bad("result", e))?;
            let r = &v.report;
            let seed_tx = r.seed.split([':', ' ']).next().unwrap_or_default();
            if normalize_txid(&req.txid)? != seed_tx || req.direction != r.direction {
                return Err(ServiceError::invalid(
                    "the trace result does not belong to its request",
                ));
            }
            Ok(entry(
                Chain::Bitcoin,
                r.direction,
                r.seed.clone(),
                r.seed_amount.to_string(),
                "BTC".into(),
                8,
                r.leads.iter().map(|l| lead(&l.kind)).collect(),
                v.generated_at,
                v.data.as_ref(),
                r.config.continued_from.clone(),
            ))
        }
        TraceKind::Account => {
            let req = AccountTraceRequest::deserialize(request).map_err(|e| bad("request", e))?;
            let v = AccountTraceView::deserialize(view).map_err(|e| bad("result", e))?;
            let r = &v.report;
            if req.chain != r.chain
                || normalize_tx_hash(r.chain, &req.hash)? != r.seed_tx
                || req.direction != r.direction
            {
                return Err(ServiceError::invalid(
                    "the trace result does not belong to its request",
                ));
            }
            Ok(entry(
                r.chain,
                r.direction,
                r.seed.clone(),
                r.seed_amount.to_string(),
                r.seed_asset.symbol.clone(),
                r.seed_asset.decimals,
                r.leads.iter().map(|l| lead(&l.kind)).collect(),
                v.generated_at,
                v.data.as_ref(),
                r.config.continued_from.clone(),
            ))
        }
    }
}

/// "Forward from 1a2b3c4d…:0" (the seed shortened as the UI shows it).
fn default_title(e: &CaseTraceEntry) -> String {
    let dir = match e.direction {
        Direction::Forward => "Forward",
        Direction::Backward => "Backward",
    };
    let short = |s: &str| {
        if s.len() > 16 && s.is_ascii() {
            format!("{}…{}", &s[..8], &s[s.len() - 6..])
        } else {
            s.to_string()
        }
    };
    let seed: Vec<String> = e
        .seed
        .split(' ')
        .map(|part| match part.split_once(':') {
            Some((tx, vout)) => format!("{}:{vout}", short(tx)),
            None => short(part),
        })
        .collect();
    let chain = match e.chain {
        Chain::Bitcoin => String::new(),
        c => format!(" on {}", c.display_name()),
    };
    format!("{dir}{chain} from {}", seed.join(" "))
}

fn check_view_state(v: Option<Value>) -> Result<Option<Value>> {
    match v {
        Some(Value::Null) | None => Ok(None),
        Some(v) => {
            if serde_json::to_vec(&v)
                .map(|b| b.len())
                .unwrap_or(usize::MAX)
                > MAX_VIEW_STATE
            {
                return Err(ServiceError::invalid("the saved screen state is too large"));
            }
            Ok(Some(v))
        }
    }
}

/// The address or transaction id as trace reports write it.
fn normalize_item(chain: Chain, target: AnnotationTarget, item: &str) -> Result<String> {
    let item = item.trim();
    Ok(match target {
        AnnotationTarget::Address => Address::parse(chain, item)?.to_string(),
        AnnotationTarget::Transaction => match chain {
            Chain::Bitcoin => normalize_txid(item)?,
            c => normalize_tx_hash(c, item)?,
        },
    })
}

impl CaseStore {
    pub fn new(dir: PathBuf) -> Self {
        CaseStore { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn case_dir(&self, id: &str) -> Result<PathBuf> {
        Ok(self.dir.join(check_case_id(id)?))
    }

    fn lock(&self, id: &str) -> Result<FileLock> {
        let dir = self.case_dir(id)?;
        if !dir.join("case.json").exists() {
            return Err(not_found(id));
        }
        FileLock::acquire(
            dir.join("case.lock"),
            "the case is busy (another ChainTrail window is saving it); try again",
        )
    }

    fn read(&self, id: &str) -> Result<CaseFile> {
        let path = self.case_dir(id)?.join("case.json");
        if !path.exists() {
            return Err(not_found(id));
        }
        read_json(&path, CASE_FORMAT)
    }

    fn write(&self, case: &mut CaseFile) -> Result<()> {
        case.updated_at = now().max(case.updated_at);
        case.version = CASE_VERSION;
        let path = self.case_dir(&case.id)?.join("case.json");
        let json =
            serde_json::to_vec_pretty(case).map_err(|e| ServiceError::internal(e.to_string()))?;
        write_atomic(&path, json)?;
        Ok(())
    }

    /// Read, change and write one case under its lock; then log what the change says it did.
    fn change(
        &self,
        id: &str,
        f: impl FnOnce(&mut CaseFile, &mut Vec<ActivityEntry>) -> Result<()>,
    ) -> Result<CaseFile> {
        let _lock = self.lock(id)?;
        let mut case = self.read(id)?;
        let mut log = Vec::new();
        f(&mut case, &mut log)?;
        self.write(&mut case)?;
        self.log_after(&case.id, &log);
        Ok(case)
    }

    pub fn list(&self) -> CaseListView {
        let (cases, problems) = self.all_cases();
        CaseListView {
            cases: cases
                .into_iter()
                .map(|c| CaseSummary {
                    traces: c.traces.len(),
                    annotations: c.annotations.len(),
                    findings: c.findings.len(),
                    id: c.id,
                    title: c.title,
                    created_at: c.created_at,
                    updated_at: c.updated_at,
                })
                .collect(),
            problems,
            folder: self.dir.display().to_string(),
        }
    }

    /// Every case that can be read, most recently changed first, and what could not be read.
    fn all_cases(&self) -> (Vec<CaseFile>, Vec<String>) {
        let mut cases = Vec::new();
        let mut problems = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !e.path().is_dir() || check_case_id(&name).is_err() {
                    continue;
                }
                if !e.path().join("case.json").exists() {
                    // A folder still being created, or left by a failed import.
                    continue;
                }
                match self.read(&name) {
                    Ok(c) => cases.push(c),
                    Err(err) => problems.push(format!("Case {name} could not be read: {err}")),
                }
            }
        }
        cases.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
        problems.sort();
        (cases, problems)
    }

    /// A new, empty case folder with a fresh id.
    fn new_folder(&self) -> Result<String> {
        std::fs::create_dir_all(&self.dir)?;
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let day = &ct_core::time::format_utc(t.as_secs())[..10];
        let mut seed = t.as_nanos() as u64 ^ (u64::from(std::process::id()) << 32);
        for _ in 0..64 {
            // splitmix64: spreads the clock over the six hex digits.
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            let id = format!("{day}-{:06x}", z & 0xFF_FFFF);
            match std::fs::create_dir(self.dir.join(&id)) {
                Ok(()) => return Ok(id),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(ServiceError::internal("could not find a free case id"))
    }

    pub fn create(&self, req: CaseCreateRequest) -> Result<CaseFile> {
        let title = check_title("case", &req.title)?;
        let notes = check_text(
            "case notes",
            req.notes.as_deref().unwrap_or(""),
            MAX_CASE_NOTES,
            true,
        )?;
        let id = self.new_folder()?;
        let t = now();
        let mut case = CaseFile {
            format: CASE_FORMAT.into(),
            version: CASE_VERSION,
            id,
            title,
            notes,
            created_at: t,
            updated_at: t,
            next_trace: 1,
            traces: Vec::new(),
            annotations: Vec::new(),
            next_finding: 1,
            findings: Vec::new(),
            next_bookmark: 1,
            bookmarks: Vec::new(),
        };
        if let Err(e) = self.write(&mut case) {
            let _ = std::fs::remove_dir_all(self.dir.join(&case.id));
            return Err(e);
        }
        self.log_after(
            &case.id,
            &[ActivityEntry::new(
                ActivityKind::CaseCreated,
                "case",
                format!("Case started: {}", case.title),
            )],
        );
        Ok(case)
    }

    pub fn get(&self, id: &str) -> Result<CaseFile> {
        self.read(id)
    }

    pub fn update(&self, req: CaseUpdateRequest) -> Result<CaseFile> {
        let title = req
            .title
            .as_deref()
            .map(|t| check_title("case", t))
            .transpose()?;
        let notes = req
            .notes
            .as_deref()
            .map(|n| check_text("case notes", n, MAX_CASE_NOTES, true))
            .transpose()?;
        let previous = req
            .previous_notes
            .as_deref()
            .map(|n| n.replace("\r\n", "\n").replace('\r', "\n"));
        self.change(&req.id, |c, log| {
            if let Some(n) = notes {
                if previous.as_ref().is_some_and(|p| *p != c.notes) {
                    return Err(conflict("case notes"));
                }
                if n != c.notes {
                    let old = std::mem::replace(&mut c.notes, n);
                    log.push(
                        ActivityEntry::new(
                            ActivityKind::CaseNotesChanged,
                            "notes",
                            "Case notes changed",
                        )
                        .with_previous(old),
                    );
                }
            }
            if let Some(t) = title
                && t != c.title
            {
                let old = std::mem::replace(&mut c.title, t);
                log.push(
                    ActivityEntry::new(
                        ActivityKind::CaseRenamed,
                        "case",
                        format!("Case renamed from “{old}” to “{}”", c.title),
                    )
                    .with_previous(old),
                );
            }
            Ok(())
        })
    }

    /// Deletes the case folder and everything in it.
    pub fn delete(&self, id: &str) -> Result<()> {
        let dir = self.case_dir(id)?;
        if !dir.join("case.json").exists() {
            return Err(not_found(id));
        }
        let lock = self.lock(id)?;
        // Moved out of the cases folder first, so a half-deleted case is never listed.
        let gone = self.dir.join(format!(".deleting-{id}"));
        let _ = std::fs::remove_dir_all(&gone);
        std::fs::rename(&dir, &gone)?;
        drop(lock);
        std::fs::remove_dir_all(&gone)?;
        Ok(())
    }

    pub fn add_trace(&self, req: CaseAddTraceRequest) -> Result<CaseFile> {
        self.add_trace_with(req, None)
    }

    /// Save a trace with the facts it read (an evidence file, [`crate::evidence`]).
    pub fn add_trace_with(
        &self,
        req: CaseAddTraceRequest,
        evidence: Option<Vec<u8>>,
    ) -> Result<CaseFile> {
        let title = req
            .title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .map(|t| check_title("trace", t))
            .transpose()?;
        let note = check_text(
            "trace note",
            req.note.as_deref().unwrap_or(""),
            MAX_TRACE_NOTE,
            true,
        )?;
        let view_state = check_view_state(req.view_state)?;
        // Checked before the lock: reading a large result takes a moment.
        let mut entry = summarize(String::new(), req.kind, &req.request, &req.view)?;
        let mut saved = SavedTrace {
            format: TRACE_FORMAT.into(),
            version: FORMAT_VERSION,
            id: String::new(),
            kind: req.kind,
            saved_at: entry.saved_at,
            request: req.request,
            view: req.view,
            view_state,
        };
        self.change(&req.id, |c, log| {
            if c.traces.len() >= MAX_TRACES {
                return Err(ServiceError::invalid(format!(
                    "A case holds at most {MAX_TRACES} traces; start another case."
                )));
            }
            let id = format!("t{}", c.next_trace);
            c.next_trace += 1;
            entry.id = id.clone();
            entry.title = title.unwrap_or_else(|| default_title(&entry));
            entry.note = note;
            saved.id = id.clone();
            let dir = self.case_dir(&c.id)?.join("traces");
            std::fs::create_dir_all(&dir)?;
            let json =
                serde_json::to_vec(&saved).map_err(|e| ServiceError::internal(e.to_string()))?;
            write_atomic(&dir.join(format!("{id}.json")), json)?;
            if let Some(e) = &evidence {
                write_atomic(&dir.join(format!("{id}.evidence.json")), e)?;
            }
            log.push(ActivityEntry::new(
                ActivityKind::TraceSaved,
                format!("trace:{id}"),
                format!("Trace saved as {id}: {}", entry.title),
            ));
            c.traces.push(entry);
            Ok(())
        })
    }

    /// The facts a saved trace read, if they were kept with it.
    pub fn read_evidence(&self, id: &str, trace: &str) -> Result<Option<Vec<u8>>> {
        let path = self
            .case_dir(id)?
            .join("traces")
            .join(format!("{}.evidence.json", check_trace_id(trace)?));
        match std::fs::read(&path) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn read_trace(&self, id: &str, trace: &str) -> Result<SavedTrace> {
        let path = self
            .case_dir(id)?
            .join("traces")
            .join(format!("{}.json", check_trace_id(trace)?));
        if !path.exists() {
            return Err(ServiceError::new(
                ErrorKind::NotFound,
                format!("The saved trace {trace} is missing from case {id}."),
            ));
        }
        read_json(&path, TRACE_FORMAT)
    }

    /// Where the investigator was in the case. A case never opened (or whose workspace file
    /// was lost) has an empty one; a trace removed since is forgotten. A damaged or newer file
    /// reads as empty: it is UI state only, and the case itself is untouched.
    pub fn workspace(&self, id: &str) -> Result<CaseWorkspace> {
        let case = self.read(id)?;
        let path = self.case_dir(id)?.join("workspace.json");
        let mut w = if path.exists() {
            read_json::<CaseWorkspace>(&path, WORKSPACE_FORMAT).unwrap_or_default()
        } else {
            CaseWorkspace::default()
        };
        if w.last_trace
            .as_ref()
            .is_some_and(|t| !case.traces.iter().any(|e| &e.id == t))
        {
            w.last_trace = None;
            w.view_state = None;
        }
        w.format = WORKSPACE_FORMAT.into();
        w.version = FORMAT_VERSION;
        Ok(w)
    }

    /// Remembers the saved trace open in the case and what is on screen. Written atomically
    /// without the case lock: it never changes `case.json`, and the last writer wins.
    pub fn set_workspace(&self, req: CaseWorkspaceRequest) -> Result<CaseWorkspace> {
        let trace = check_trace_id(&req.last_trace)?.to_string();
        let view_state = check_view_state(req.view_state)?;
        let case = self.read(&req.id)?;
        if !case.traces.iter().any(|e| e.id == trace) {
            return Err(ServiceError::new(
                ErrorKind::NotFound,
                format!("Case {} has no saved trace {trace}.", case.id),
            ));
        }
        let w = CaseWorkspace {
            format: WORKSPACE_FORMAT.into(),
            version: FORMAT_VERSION,
            updated_at: now(),
            last_trace: Some(trace),
            view_state,
        };
        let json =
            serde_json::to_vec_pretty(&w).map_err(|e| ServiceError::internal(e.to_string()))?;
        let path = self.case_dir(&case.id)?.join("workspace.json");
        write_atomic(&path, json)?;
        let _ = std::fs::remove_file(path.with_extension("json.bak"));
        Ok(w)
    }

    pub fn trace(&self, id: &str, trace: &str) -> Result<CaseTraceView> {
        check_trace_id(trace)?;
        let case = self.read(id)?;
        let entry = case
            .traces
            .iter()
            .find(|t| t.id == trace)
            .cloned()
            .ok_or_else(|| {
                ServiceError::new(
                    ErrorKind::NotFound,
                    format!("Case {id} has no saved trace {trace} (it may have been removed)."),
                )
            })?;
        let saved = self.read_trace(id, trace)?;
        Ok(CaseTraceView {
            case_id: case.id,
            case_title: case.title,
            entry,
            request: saved.request,
            view: saved.view,
            view_state: saved.view_state,
        })
    }

    pub fn update_trace(&self, req: CaseUpdateTraceRequest) -> Result<CaseFile> {
        let trace = check_trace_id(&req.trace)?.to_string();
        let title = req
            .title
            .as_deref()
            .map(|t| check_title("trace", t))
            .transpose()?;
        let note = req
            .note
            .as_deref()
            .map(|n| check_text("trace note", n, MAX_TRACE_NOTE, true))
            .transpose()?;
        let previous = req
            .previous_note
            .as_deref()
            .map(|n| n.replace("\r\n", "\n").replace('\r', "\n"));
        let view_state = match req.view_state {
            Some(v) => Some(check_view_state(Some(v))?),
            None => None,
        };
        self.change(&req.id, |c, log| {
            let e = c.traces.iter_mut().find(|t| t.id == trace).ok_or_else(|| {
                ServiceError::new(ErrorKind::NotFound, format!("no saved trace {trace}"))
            })?;
            if let Some(n) = note {
                if previous.as_ref().is_some_and(|p| *p != e.note) {
                    return Err(conflict("trace note"));
                }
                if n != e.note {
                    let old = std::mem::replace(&mut e.note, n);
                    log.push(
                        ActivityEntry::new(
                            ActivityKind::TraceNoteChanged,
                            format!("trace:{trace}"),
                            format!("Note on saved trace {trace} changed"),
                        )
                        .with_previous(old),
                    );
                }
            }
            if let Some(t) = title
                && t != e.title
            {
                let old = std::mem::replace(&mut e.title, t);
                log.push(
                    ActivityEntry::new(
                        ActivityKind::TraceRenamed,
                        format!("trace:{trace}"),
                        format!("Saved trace {trace} renamed to “{}”", e.title),
                    )
                    .with_previous(old),
                );
            }
            if let Some(state) = view_state {
                let mut saved = self.read_trace(&c.id, &trace)?;
                saved.view_state = state;
                let json = serde_json::to_vec(&saved)
                    .map_err(|e| ServiceError::internal(e.to_string()))?;
                let path = self
                    .case_dir(&c.id)?
                    .join("traces")
                    .join(format!("{trace}.json"));
                write_atomic(&path, json)?;
                // Only the newest copy of a large trace is kept.
                let _ = std::fs::remove_file(path.with_extension("json.bak"));
            }
            Ok(())
        })
    }

    pub fn remove_trace(&self, id: &str, trace: &str) -> Result<CaseFile> {
        let trace = check_trace_id(trace)?.to_string();
        self.change(id, |c, log| {
            let Some(at) = c.traces.iter().position(|t| t.id == trace) else {
                return Err(ServiceError::new(
                    ErrorKind::NotFound,
                    format!("no saved trace {trace}"),
                ));
            };
            let gone = c.traces.remove(at);
            log.push(
                ActivityEntry::new(
                    ActivityKind::TraceRemoved,
                    format!("trace:{trace}"),
                    format!("Saved trace {trace} removed: {}", gone.title),
                )
                .with_previous(&gone),
            );
            let dir = self.case_dir(&c.id)?.join("traces");
            let _ = std::fs::remove_file(dir.join(format!("{trace}.json")));
            let _ = std::fs::remove_file(dir.join(format!("{trace}.evidence.json")));
            Ok(())
        })
    }

    pub fn annotate(&self, req: CaseAnnotateRequest) -> Result<CaseFile> {
        let item = normalize_item(req.chain, req.target, &req.item)?;
        let note = check_text("note", req.note.trim_end(), MAX_ANNOTATION, true)?;
        let previous = req
            .previous
            .as_deref()
            .map(|n| n.replace("\r\n", "\n").replace('\r', "\n"));
        self.change(&req.id, |c, log| {
            let subject = format!(
                "note:{}:{}:{item}",
                req.chain.as_str(),
                match req.target {
                    AnnotationTarget::Address => "address",
                    AnnotationTarget::Transaction => "transaction",
                }
            );
            let what = memory::record_text(&match req.target {
                AnnotationTarget::Address => RecordRef::Address {
                    chain: req.chain,
                    address: item.clone(),
                },
                AnnotationTarget::Transaction => RecordRef::Transaction {
                    chain: req.chain,
                    txid: item.clone(),
                },
            });
            let at = c
                .annotations
                .iter()
                .position(|a| a.chain == req.chain && a.target == req.target && a.item == item);
            let current = at.map(|i| c.annotations[i].note.as_str()).unwrap_or("");
            if previous.as_deref().is_some_and(|p| p.trim_end() != current) {
                return Err(conflict("note"));
            }
            match (at, note.trim().is_empty()) {
                (Some(i), true) => {
                    let gone = c.annotations.remove(i);
                    log.push(
                        ActivityEntry::new(ActivityKind::NoteRemoved, subject, format!("Note on {what} removed"))
                            .with_previous(gone.note),
                    );
                }
                (Some(i), false) => {
                    if c.annotations[i].note != note {
                        let old = std::mem::replace(&mut c.annotations[i].note, note);
                        c.annotations[i].updated_at = now();
                        log.push(
                            ActivityEntry::new(ActivityKind::NoteChanged, subject, format!("Note on {what} changed"))
                                .with_previous(old),
                        );
                    }
                }
                (None, true) => {}
                (None, false) => {
                    if c.annotations.len() >= MAX_ANNOTATIONS {
                        return Err(ServiceError::invalid(format!(
                            "A case holds at most {MAX_ANNOTATIONS} notes on addresses and transactions."
                        )));
                    }
                    c.annotations.push(Annotation {
                        chain: req.chain,
                        target: req.target,
                        item,
                        note,
                        updated_at: now(),
                    });
                    log.push(ActivityEntry::new(
                        ActivityKind::NoteWritten,
                        subject,
                        format!("Note on {what} written"),
                    ));
                }
            }
            Ok(())
        })
    }

    pub fn export(&self, id: &str) -> Result<CaseExport> {
        // Under the lock, so the traces listed are the traces included.
        let _lock = self.lock(id)?;
        let case = self.read(id)?;
        let traces = case
            .traces
            .iter()
            .map(|t| self.read_trace(id, &t.id))
            .collect::<Result<Vec<_>>>()?;
        let mut evidence = std::collections::BTreeMap::new();
        for t in &case.traces {
            if let Some(b) = self.read_evidence(id, &t.id)?
                && let Ok(text) = String::from_utf8(b)
            {
                evidence.insert(t.id.clone(), text);
            }
        }
        self.log_after(
            id,
            &[ActivityEntry::new(
                ActivityKind::CaseExported,
                "case",
                "Case exported to a case file",
            )],
        );
        Ok(CaseExport {
            format: EXPORT_FORMAT.into(),
            version: CASE_VERSION,
            exported_at: now(),
            app_version: crate::app_version(),
            case,
            traces,
            evidence,
        })
    }

    /// Adds an exported case as a new case (a new id: an import never replaces a case). Every
    /// trace and note is checked as if it were saved here.
    pub fn import(&self, bundle: Value) -> Result<CaseFile> {
        check_format(&bundle, EXPORT_FORMAT, "This file")?;
        let export = CaseExport::deserialize(&bundle)
            .map_err(|e| ServiceError::invalid(format!("This case file is damaged: {e}")))?;
        let src = export.case;
        if src.traces.len() > MAX_TRACES
            || src.annotations.len() > MAX_ANNOTATIONS
            || src.findings.len() > MAX_FINDINGS
            || src.bookmarks.len() > MAX_BOOKMARKS
        {
            return Err(ServiceError::invalid(
                "This case file holds too many traces, notes, findings or bookmarks.",
            ));
        }
        let mut case = CaseFile {
            format: CASE_FORMAT.into(),
            version: CASE_VERSION,
            id: String::new(),
            title: check_title("case", &src.title)?,
            notes: check_text("case notes", &src.notes, MAX_CASE_NOTES, true)?,
            created_at: src.created_at,
            updated_at: now(),
            next_trace: 1,
            traces: Vec::new(),
            annotations: Vec::new(),
            next_finding: 1,
            findings: Vec::new(),
            next_bookmark: 1,
            bookmarks: Vec::new(),
        };
        let mut files = Vec::new();
        for entry in &src.traces {
            let saved = export
                .traces
                .iter()
                .find(|t| t.id == entry.id)
                .ok_or_else(|| {
                    ServiceError::invalid(format!("This case file lacks its trace {}.", entry.id))
                })?;
            // Trace ids are kept (findings and bookmarks point to them); numbers are never
            // reused, so the new case continues after the highest one the old case used.
            let id = check_trace_id(&entry.id)?.to_string();
            if case.traces.iter().any(|t| t.id == id) {
                return Err(ServiceError::invalid(format!(
                    "This case file lists its trace {id} twice."
                )));
            }
            let n: u32 = id[1..].parse().unwrap_or(u32::MAX - 1);
            case.next_trace = case.next_trace.max(src.next_trace).max(n.saturating_add(1));
            let mut e = summarize(id.clone(), saved.kind, &saved.request, &saved.view)?;
            e.title = check_title("trace", &entry.title)?;
            e.note = check_text("trace note", &entry.note, MAX_TRACE_NOTE, true)?;
            e.saved_at = entry.saved_at;
            let file = SavedTrace {
                format: TRACE_FORMAT.into(),
                version: FORMAT_VERSION,
                id: id.clone(),
                kind: saved.kind,
                saved_at: entry.saved_at,
                request: saved.request.clone(),
                view: saved.view.clone(),
                view_state: check_view_state(saved.view_state.clone())?,
            };
            case.traces.push(e);
            // Its evidence comes along when it is a well-formed evidence file.
            let ev = export.evidence.get(&entry.id).and_then(|text| {
                crate::evidence::Evidence::from_file(text.as_bytes()).ok()?;
                Some(text.as_bytes().to_vec())
            });
            files.push((file, ev));
        }
        for a in &src.annotations {
            case.annotations.push(Annotation {
                chain: a.chain,
                target: a.target,
                item: normalize_item(a.chain, a.target, &a.item)?,
                note: check_text("note", &a.note, MAX_ANNOTATION, true)?,
                updated_at: a.updated_at,
            });
        }
        memory::import_memory(&mut case, &src)?;
        case.id = self.new_folder()?;
        let written = (|| -> Result<()> {
            let dir = self.dir.join(&case.id).join("traces");
            std::fs::create_dir_all(&dir)?;
            for (f, ev) in &files {
                let json =
                    serde_json::to_vec(f).map_err(|e| ServiceError::internal(e.to_string()))?;
                write_atomic(&dir.join(format!("{}.json", f.id)), json)?;
                if let Some(ev) = ev {
                    write_atomic(&dir.join(format!("{}.evidence.json", f.id)), ev)?;
                }
            }
            // Last: the case appears in the list only once all its traces are written.
            self.write(&mut case)
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_dir_all(self.dir.join(&case.id));
            return Err(e);
        }
        self.log_after(
            &case.id,
            &[ActivityEntry::new(
                ActivityKind::CaseImported,
                "case",
                format!(
                    "Case imported from a case file exported {} (ChainTrail {})",
                    ct_core::time::format_utc(export.exported_at),
                    export
                        .app_version
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(40)
                        .collect::<String>()
                ),
            )],
        );
        Ok(case)
    }
}

#[cfg(test)]
mod tests;
