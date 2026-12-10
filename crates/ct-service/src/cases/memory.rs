//! The investigation's memory around its traces (ADR-0036, stage 2): structured findings,
//! bookmarks, and the records they point to.
//!
//! A finding keeps the **observation** (the investigator's summary of what the records show,
//! with the records themselves linked) apart from the **assessment** (what the investigator
//! concludes from them). Both are the investigator's own words, shown as theirs: ChainTrail
//! never writes, scores or upgrades either (ADR-0005). The confidence on a finding is the
//! investigator's own, not computed. The linked records are what can be checked: addresses and
//! transactions on a named chain, saved traces and their leads.
//!
//! A record a finding or bookmark points to may go away (a saved trace removed, a finding
//! removed). The reference is kept as it was and shown as gone, never dropped silently: the
//! completeness check before a report lists it (ADR-0036, stage 5).

use ct_core::Chain;
use serde::{Deserialize, Serialize};

use super::{
    ActivityEntry, ActivityKind, AnnotationTarget, CaseFile, CaseStore, check_text, check_title,
    check_trace_id, conflict, normalize_item, now,
};
use crate::error::{ErrorKind, Result, ServiceError};

/// Most findings in one case.
pub const MAX_FINDINGS: usize = 1_000;
/// Most records linked to one finding.
pub const MAX_RECORDS: usize = 200;
/// Longest text field of a finding (observation, assessment, limitations, questions).
pub const MAX_FINDING_TEXT: usize = 20_000;
/// Most bookmarks in one case.
pub const MAX_BOOKMARKS: usize = 5_000;
/// Longest note on a bookmark.
pub const MAX_BOOKMARK_NOTE: usize = 2_000;

/// What a finding or bookmark points to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordRef {
    /// An address on a chain (normalised as trace reports write it).
    Address { chain: Chain, address: String },
    /// A transaction on a chain.
    Transaction { chain: Chain, txid: String },
    /// A saved trace of this case.
    Trace { trace: String },
    /// One lead of a saved trace of this case (its index in the trace's leads).
    Lead { trace: String, lead: usize },
    /// A finding of this case (bookmarks only).
    Finding { finding: String },
}

/// The investigator's own confidence in a finding's assessment. Not computed by ChainTrail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingConfidence {
    Low,
    Moderate,
    High,
}

/// A structured finding: what the records show, kept apart from what the investigator
/// concludes from them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// `f1`, `f2`, …: never reused in a case.
    pub id: String,
    pub title: String,
    /// The investigator's summary of what the linked records show.
    #[serde(default)]
    pub observation: String,
    /// The records the observation rests on.
    #[serde(default)]
    pub records: Vec<RecordRef>,
    /// What the investigator concludes (an assessment, never a fact).
    #[serde(default)]
    pub assessment: String,
    /// The investigator's own confidence in the assessment, if they gave one.
    #[serde(default)]
    pub confidence: Option<FindingConfidence>,
    /// What the records do not establish.
    #[serde(default)]
    pub limitations: String,
    /// Questions still open.
    #[serde(default)]
    pub questions: String,
    pub created_at: u64,
    pub updated_at: u64,
}

/// A named pin on something in the case, to find it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    /// `b1`, `b2`, …: never reused in a case.
    pub id: String,
    pub name: String,
    pub target: RecordRef,
    #[serde(default)]
    pub note: String,
    pub created_at: u64,
}

/// Add a finding (`finding` absent) or replace one's fields. `previous_updated_at`: the
/// finding's `updated_at` the editor started from; refused if it changed meanwhile.
#[derive(Debug, Clone, Deserialize)]
pub struct CaseFindingRequest {
    pub id: String,
    #[serde(default)]
    pub finding: Option<String>,
    #[serde(default)]
    pub previous_updated_at: Option<u64>,
    pub title: String,
    #[serde(default)]
    pub observation: String,
    #[serde(default)]
    pub records: Vec<RecordRef>,
    #[serde(default)]
    pub assessment: String,
    #[serde(default)]
    pub confidence: Option<FindingConfidence>,
    #[serde(default)]
    pub limitations: String,
    #[serde(default)]
    pub questions: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseFindingIdRequest {
    pub id: String,
    pub finding: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseBookmarkRequest {
    pub id: String,
    pub name: String,
    pub target: RecordRef,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseBookmarkIdRequest {
    pub id: String,
    pub bookmark: String,
}

fn check_numbered_id(id: &str, prefix: char, what: &str) -> Result<()> {
    let ok = id.len() >= 2
        && id.len() <= 10
        && id.starts_with(prefix)
        && id[1..].bytes().all(|b| b.is_ascii_digit())
        && !id[1..].starts_with('0');
    if ok {
        Ok(())
    } else {
        Err(ServiceError::invalid(format!("not a {what} id: {id:?}")))
    }
}

pub(super) fn check_finding_id(id: &str) -> Result<()> {
    check_numbered_id(id, 'f', "finding")
}

pub(super) fn check_bookmark_id(id: &str) -> Result<()> {
    check_numbered_id(id, 'b', "bookmark")
}

fn trace_missing(trace: &str) -> ServiceError {
    ServiceError::new(
        ErrorKind::NotFound,
        format!("The case has no saved trace {trace}."),
    )
}

/// A reference as it is stored: addresses and transactions normalised, saved traces and
/// leads present in the case, findings only where `findings` allows them. Used for new
/// references; references stored earlier are kept even once what they point to is gone.
pub(super) fn check_record(case: &CaseFile, r: &RecordRef, findings: bool) -> Result<RecordRef> {
    Ok(match r {
        RecordRef::Address { chain, address } => RecordRef::Address {
            chain: *chain,
            address: normalize_item(*chain, AnnotationTarget::Address, address)?,
        },
        RecordRef::Transaction { chain, txid } => RecordRef::Transaction {
            chain: *chain,
            txid: normalize_item(*chain, AnnotationTarget::Transaction, txid)?,
        },
        RecordRef::Trace { trace } => {
            check_trace_id(trace)?;
            if !case.traces.iter().any(|t| &t.id == trace) {
                return Err(trace_missing(trace));
            }
            r.clone()
        }
        RecordRef::Lead { trace, lead } => {
            check_trace_id(trace)?;
            let e = case
                .traces
                .iter()
                .find(|t| &t.id == trace)
                .ok_or_else(|| trace_missing(trace))?;
            if *lead >= e.leads {
                return Err(ServiceError::invalid(format!(
                    "Saved trace {trace} has {} leads; there is no lead {}.",
                    e.leads,
                    lead + 1
                )));
            }
            r.clone()
        }
        RecordRef::Finding { finding } => {
            if !findings {
                return Err(ServiceError::invalid(
                    "A finding rests on records (addresses, transactions, saved traces and their leads), not on other findings.",
                ));
            }
            check_finding_id(finding)?;
            if !case.findings.iter().any(|f| &f.id == finding) {
                return Err(ServiceError::new(
                    ErrorKind::NotFound,
                    format!("The case has no finding {finding}."),
                ));
            }
            r.clone()
        }
    })
}

/// Checks a finding's fields. `old` are the records the finding had: those are kept even if
/// what they point to is gone; new ones must exist.
pub(super) fn check_finding(
    case: &CaseFile,
    req: &CaseFindingRequest,
    old: &[RecordRef],
) -> Result<(String, Vec<RecordRef>, [String; 4])> {
    let title = check_title("finding", &req.title)?;
    if req.records.len() > MAX_RECORDS {
        return Err(ServiceError::invalid(format!(
            "A finding links at most {MAX_RECORDS} records."
        )));
    }
    let mut records: Vec<RecordRef> = Vec::new();
    for r in &req.records {
        let r = if old.contains(r) {
            r.clone()
        } else {
            check_record(case, r, false)?
        };
        if !records.contains(&r) {
            records.push(r);
        }
    }
    let text = |what: &str, s: &str| check_text(what, s.trim_end(), MAX_FINDING_TEXT, true);
    Ok((
        title,
        records,
        [
            text("observation", &req.observation)?,
            text("assessment", &req.assessment)?,
            text("limitations", &req.limitations)?,
            text("open questions", &req.questions)?,
        ],
    ))
}

pub(super) fn new_finding(
    id: String,
    title: String,
    records: Vec<RecordRef>,
    [observation, assessment, limitations, questions]: [String; 4],
    confidence: Option<FindingConfidence>,
) -> Finding {
    let t = now();
    Finding {
        id,
        title,
        observation,
        records,
        assessment,
        confidence,
        limitations,
        questions,
        created_at: t,
        updated_at: t,
    }
}

pub(super) fn check_bookmark(case: &CaseFile, req: &CaseBookmarkRequest) -> Result<Bookmark> {
    let name = check_title("bookmark", &req.name)?;
    let note = check_text(
        "bookmark note",
        req.note.trim_end(),
        MAX_BOOKMARK_NOTE,
        true,
    )?;
    let target = check_record(case, &req.target, true)?;
    if let Some(b) = case.bookmarks.iter().find(|b| b.target == target) {
        return Err(ServiceError::invalid(format!(
            "This is already bookmarked as “{}”.",
            b.name
        )));
    }
    Ok(Bookmark {
        id: String::new(),
        name,
        target,
        note,
        created_at: now(),
    })
}

/// "address 1A1zP1…" etc.: a record in words, for the activity log.
pub(super) fn record_text(r: &RecordRef) -> String {
    let short = |s: &str| {
        if s.len() > 16 && s.is_ascii() {
            format!("{}…{}", &s[..8], &s[s.len() - 6..])
        } else {
            s.to_string()
        }
    };
    match r {
        RecordRef::Address { chain, address } => {
            format!("address {} on {}", short(address), chain.display_name())
        }
        RecordRef::Transaction { chain, txid } => {
            format!("transaction {} on {}", short(txid), chain.display_name())
        }
        RecordRef::Trace { trace } => format!("saved trace {trace}"),
        RecordRef::Lead { trace, lead } => format!("lead {} of saved trace {trace}", lead + 1),
        RecordRef::Finding { finding } => format!("finding {finding}"),
    }
}

/// The number in an id like `f12`, for counters that continue after imported ids.
fn number(id: &str) -> u32 {
    id[1..].parse().unwrap_or(u32::MAX - 1)
}

/// Copies an exported case's findings and bookmarks into the case being imported, checked as if
/// they were written here. Ids are kept (they point to each other and to the kept trace ids); a
/// reference to something the exported case no longer had stays as it was, shown as gone.
pub(super) fn import_memory(case: &mut CaseFile, src: &CaseFile) -> Result<()> {
    for f in &src.findings {
        check_finding_id(&f.id)?;
        if case.findings.iter().any(|g| g.id == f.id) {
            return Err(ServiceError::invalid(format!(
                "This case file lists its finding {} twice.",
                f.id
            )));
        }
        let req = CaseFindingRequest {
            id: String::new(),
            finding: Some(f.id.clone()),
            previous_updated_at: None,
            title: f.title.clone(),
            observation: f.observation.clone(),
            records: f.records.clone(),
            assessment: f.assessment.clone(),
            confidence: f.confidence,
            limitations: f.limitations.clone(),
            questions: f.questions.clone(),
        };
        // Its references are kept as exported, but each must be well formed.
        for r in &f.records {
            check_imported_record(r, false)?;
        }
        let (title, records, text) = check_finding(case, &req, &f.records)?;
        let mut g = new_finding(f.id.clone(), title, records, text, f.confidence);
        g.created_at = f.created_at;
        g.updated_at = f.updated_at;
        case.findings.push(g);
        case.next_finding = case
            .next_finding
            .max(src.next_finding)
            .max(number(&f.id).saturating_add(1));
    }
    for b in &src.bookmarks {
        check_bookmark_id(&b.id)?;
        if case.bookmarks.iter().any(|c| c.id == b.id) {
            return Err(ServiceError::invalid(format!(
                "This case file lists its bookmark {} twice.",
                b.id
            )));
        }
        let target = check_imported_record(&b.target, true)?;
        case.bookmarks.push(Bookmark {
            id: b.id.clone(),
            name: check_title("bookmark", &b.name)?,
            target,
            note: check_text("bookmark note", b.note.trim_end(), MAX_BOOKMARK_NOTE, true)?,
            created_at: b.created_at,
        });
        case.next_bookmark = case
            .next_bookmark
            .max(src.next_bookmark)
            .max(number(&b.id).saturating_add(1));
    }
    Ok(())
}

/// A reference from an imported file: well formed (ids, normalised addresses), whether or not
/// what it points to is still there.
fn check_imported_record(r: &RecordRef, findings: bool) -> Result<RecordRef> {
    Ok(match r {
        RecordRef::Address { chain, address } => RecordRef::Address {
            chain: *chain,
            address: normalize_item(*chain, AnnotationTarget::Address, address)?,
        },
        RecordRef::Transaction { chain, txid } => RecordRef::Transaction {
            chain: *chain,
            txid: normalize_item(*chain, AnnotationTarget::Transaction, txid)?,
        },
        RecordRef::Trace { trace } | RecordRef::Lead { trace, .. } => {
            check_trace_id(trace)?;
            r.clone()
        }
        RecordRef::Finding { finding } if findings => {
            check_finding_id(finding)?;
            r.clone()
        }
        RecordRef::Finding { .. } => {
            return Err(ServiceError::invalid(
                "A finding in this case file rests on another finding.",
            ));
        }
    })
}

fn finding_missing(id: &str) -> ServiceError {
    ServiceError::new(
        ErrorKind::NotFound,
        format!("The case has no finding {id} (it may have been removed in another window)."),
    )
}

impl CaseStore {
    /// Adds a finding, or replaces the fields of one. A change carries the `updated_at` the
    /// editor started from and is refused if the finding changed meanwhile.
    pub fn save_finding(&self, req: CaseFindingRequest) -> Result<CaseFile> {
        if let Some(f) = &req.finding {
            check_finding_id(f)?;
        }
        self.change(&req.id, |c, log| match &req.finding {
            None => {
                if c.findings.len() >= MAX_FINDINGS {
                    return Err(ServiceError::invalid(format!(
                        "A case holds at most {MAX_FINDINGS} findings."
                    )));
                }
                let (title, records, text) = check_finding(c, &req, &[])?;
                let id = format!("f{}", c.next_finding);
                c.next_finding += 1;
                log.push(ActivityEntry::new(
                    ActivityKind::FindingAdded,
                    format!("finding:{id}"),
                    format!("Finding {id} added: {title}"),
                ));
                c.findings
                    .push(new_finding(id, title, records, text, req.confidence));
                Ok(())
            }
            Some(fid) => {
                let at = c
                    .findings
                    .iter()
                    .position(|f| &f.id == fid)
                    .ok_or_else(|| finding_missing(fid))?;
                if req
                    .previous_updated_at
                    .is_some_and(|t| t != c.findings[at].updated_at)
                {
                    return Err(conflict("finding"));
                }
                let old = c.findings[at].clone();
                let (title, records, [observation, assessment, limitations, questions]) =
                    check_finding(c, &req, &old.records)?;
                let f = &mut c.findings[at];
                f.title = title;
                f.records = records;
                f.observation = observation;
                f.assessment = assessment;
                f.confidence = req.confidence;
                f.limitations = limitations;
                f.questions = questions;
                if *f == old {
                    return Ok(());
                }
                f.updated_at = now().max(old.updated_at + 1);
                log.push(
                    ActivityEntry::new(
                        ActivityKind::FindingChanged,
                        format!("finding:{fid}"),
                        format!("Finding {fid} changed: {}", f.title),
                    )
                    .with_previous(&old),
                );
                Ok(())
            }
        })
    }

    /// Removes a finding. Its last version stays in the activity log, to restore it.
    pub fn remove_finding(&self, req: CaseFindingIdRequest) -> Result<CaseFile> {
        check_finding_id(&req.finding)?;
        self.change(&req.id, |c, log| {
            let at = c
                .findings
                .iter()
                .position(|f| f.id == req.finding)
                .ok_or_else(|| finding_missing(&req.finding))?;
            let gone = c.findings.remove(at);
            log.push(
                ActivityEntry::new(
                    ActivityKind::FindingRemoved,
                    format!("finding:{}", gone.id),
                    format!("Finding {} removed: {}", gone.id, gone.title),
                )
                .with_previous(&gone),
            );
            Ok(())
        })
    }

    pub fn add_bookmark(&self, req: CaseBookmarkRequest) -> Result<CaseFile> {
        self.change(&req.id, |c, log| {
            if c.bookmarks.len() >= MAX_BOOKMARKS {
                return Err(ServiceError::invalid(format!(
                    "A case holds at most {MAX_BOOKMARKS} bookmarks."
                )));
            }
            let mut b = check_bookmark(c, &req)?;
            b.id = format!("b{}", c.next_bookmark);
            c.next_bookmark += 1;
            log.push(ActivityEntry::new(
                ActivityKind::BookmarkAdded,
                format!("bookmark:{}", b.id),
                format!("Bookmark “{}” added on {}", b.name, record_text(&b.target)),
            ));
            c.bookmarks.push(b);
            Ok(())
        })
    }

    pub fn remove_bookmark(&self, req: CaseBookmarkIdRequest) -> Result<CaseFile> {
        check_bookmark_id(&req.bookmark)?;
        self.change(&req.id, |c, log| {
            let at = c
                .bookmarks
                .iter()
                .position(|b| b.id == req.bookmark)
                .ok_or_else(|| {
                    ServiceError::new(
                        ErrorKind::NotFound,
                        format!("The case has no bookmark {}.", req.bookmark),
                    )
                })?;
            let gone = c.bookmarks.remove(at);
            log.push(
                ActivityEntry::new(
                    ActivityKind::BookmarkRemoved,
                    format!("bookmark:{}", gone.id),
                    format!("Bookmark “{}” removed", gone.name),
                )
                .with_previous(&gone),
            );
            Ok(())
        })
    }
}
