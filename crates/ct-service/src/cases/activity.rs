//! The case's activity log (ADR-0036, stage 2): `activity.jsonl` in the case folder, one JSON
//! line per meaningful action (a trace saved, notes or a finding changed, a report made, facts
//! verified), appended under the case lock after the change it records was written. Edits and
//! removals carry what was there before (`previous`), so earlier versions of notes and findings
//! can be restored. Never rewritten: a line that cannot be read is counted, not dropped.
//!
//! Only meaningful actions are logged; what is merely on screen (selections, filters) is not.

use std::io::Write;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{CaseStore, check_case_id, now};
use crate::error::{Result, ServiceError};

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    CaseCreated,
    CaseImported,
    CaseRenamed,
    CaseNotesChanged,
    CaseExported,
    TraceSaved,
    TraceRenamed,
    TraceNoteChanged,
    TraceRemoved,
    NoteWritten,
    NoteChanged,
    NoteRemoved,
    FindingAdded,
    FindingChanged,
    FindingRemoved,
    BookmarkAdded,
    BookmarkRemoved,
    FactsVerified,
    ReportMade,
    /// Written by a newer ChainTrail.
    #[serde(other)]
    Other,
}

/// One line of `activity.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub at: u64,
    pub kind: ActivityKind,
    /// What it is about: `case`, `notes`, `trace:t1`, `note:<chain>:<address|transaction>:<item>`,
    /// `finding:f1`, `bookmark:b1`.
    pub subject: String,
    /// The action in words.
    pub text: String,
    /// For edits and removals: what was there before (text, or the removed record).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Value>,
    /// Structured detail of the outcome (a verification's tallies).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ActivityEntry {
    pub fn new(kind: ActivityKind, subject: impl Into<String>, text: impl Into<String>) -> Self {
        ActivityEntry {
            at: now(),
            kind,
            subject: subject.into(),
            text: text.into(),
            previous: None,
            data: None,
        }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    pub fn with_previous(mut self, previous: impl Serialize) -> Self {
        self.previous = serde_json::to_value(previous).ok();
        self
    }
}

/// Kinds the UI may log itself: things only it sees happen (a report saved).
pub const UI_LOGGED: [ActivityKind; 1] = [ActivityKind::ReportMade];

/// Most entries returned at once.
pub const MAX_ACTIVITY_PAGE: usize = 500;

#[derive(Debug, Clone, Deserialize)]
pub struct CaseActivityRequest {
    pub id: String,
    /// Only entries about this subject (with what was there before each change).
    #[serde(default)]
    pub subject: Option<String>,
    /// Most entries (default 100).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Skip this many of the newest entries (paging back).
    #[serde(default)]
    pub skip: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseLogRequest {
    pub id: String,
    pub kind: ActivityKind,
    pub text: String,
}

/// An entry as the UI gets it.
#[derive(Debug, Clone, Serialize)]
pub struct ActivityView {
    pub at: u64,
    pub kind: ActivityKind,
    pub subject: String,
    pub text: String,
    /// What was there before; sent only when entries of one subject are asked for.
    pub previous: Option<Value>,
    /// Whether the entry keeps what was there before (an earlier version to restore).
    pub restorable: bool,
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CaseActivityView {
    /// Newest first.
    pub entries: Vec<ActivityView>,
    /// Entries matching (all of them, not only this page).
    pub total: usize,
    /// Lines of the log that could not be read (damaged, or cut by a power loss).
    pub damaged: usize,
}

impl CaseStore {
    /// Appends entries to the case's log. The caller holds the case lock.
    pub(super) fn append_activity(&self, id: &str, entries: &[ActivityEntry]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let path = self.dir.join(check_case_id(id)?).join("activity.jsonl");
        let mut buf = Vec::new();
        for e in entries {
            serde_json::to_writer(&mut buf, e)
                .map_err(|e| ServiceError::internal(e.to_string()))?;
            buf.push(b'\n');
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        f.write_all(&buf)?;
        f.sync_data()?;
        Ok(())
    }

    /// Records entries after the change they describe was written: a log that cannot be
    /// written does not undo the change (it is logged as a warning instead).
    pub(super) fn log_after(&self, id: &str, entries: &[ActivityEntry]) {
        if let Err(e) = self.append_activity(id, entries) {
            tracing::warn!("activity log of case {id} not written: {e}");
        }
    }

    /// Logs an action the UI saw happen (see [`UI_LOGGED`]).
    pub fn log(&self, req: CaseLogRequest) -> Result<()> {
        if !UI_LOGGED.contains(&req.kind) {
            return Err(ServiceError::invalid(
                "this kind of action is logged by ChainTrail itself",
            ));
        }
        let text = super::check_text("log entry", req.text.trim(), super::MAX_TITLE, false)?;
        let _lock = self.lock(&req.id)?;
        self.append_activity(&req.id, &[ActivityEntry::new(req.kind, "case", text)])
    }

    /// Logs an action under the case lock (for callers that do not hold it).
    pub(crate) fn log_locked(&self, id: &str, entry: ActivityEntry) {
        match self.lock(id) {
            Ok(_lock) => self.log_after(id, &[entry]),
            Err(e) => tracing::warn!("activity log of case {id} not written: {e}"),
        }
    }

    /// The case's log, newest first.
    pub fn activity(&self, req: CaseActivityRequest) -> Result<CaseActivityView> {
        // The case must exist (and be readable by this version).
        self.read(&req.id)?;
        let path = self.case_dir(&req.id)?.join("activity.jsonl");
        let text = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        let mut damaged = 0;
        let mut all: Vec<ActivityEntry> = Vec::new();
        for line in text.split(|b| *b == b'\n') {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match serde_json::from_slice::<ActivityEntry>(line) {
                Ok(e) => all.push(e),
                Err(_) => damaged += 1,
            }
        }
        let with_previous = req.subject.is_some();
        let matching: Vec<ActivityEntry> = all
            .into_iter()
            .rev()
            .filter(|e| req.subject.as_ref().is_none_or(|s| &e.subject == s))
            .collect();
        let limit = req.limit.unwrap_or(100).clamp(1, MAX_ACTIVITY_PAGE);
        let entries = matching
            .iter()
            .skip(req.skip.unwrap_or(0))
            .take(limit)
            .map(|e| ActivityView {
                at: e.at,
                kind: e.kind,
                subject: e.subject.clone(),
                text: e.text.clone(),
                restorable: e.previous.is_some(),
                data: e.data.clone(),
                previous: if with_previous {
                    e.previous.clone()
                } else {
                    None
                },
            })
            .collect();
        Ok(CaseActivityView {
            entries,
            total: matching.len(),
            damaged,
        })
    }
}
