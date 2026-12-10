//! Search across the cases on this computer (ADR-0036, stage 3): case titles and notes, saved
//! traces' titles, notes and seeds, notes on addresses and transactions, findings and
//! bookmarks, and, for a query that looks like an id, the data of the saved traces.
//!
//! A hit says where the text was found, in which case and on which chain. It is not a claim
//! about the chain: the investigator's own words are matched as they wrote them, and a trace's
//! data only says that the id appears in what that trace read.

use ct_core::Chain;
use serde::{Deserialize, Serialize};

use super::{AnnotationTarget, CaseFile, CaseStore, RecordRef};
use crate::error::{Result, ServiceError};

/// Shortest query (characters): one letter would match nearly everything.
pub const MIN_QUERY: usize = 2;
/// Longest query (characters).
pub const MAX_QUERY: usize = 200;
/// Most hits one search returns; `truncated` says when there were more.
pub const MAX_HITS: usize = 200;
/// Hits returned when the request gives no limit.
pub const DEFAULT_HITS: usize = 50;
/// Characters of context kept on each side of a match.
const CONTEXT: usize = 60;
/// Shortest query searched for in saved traces' data: shorter ids would match by chance.
pub const MIN_ID_QUERY: usize = 16;
/// Saved trace files larger than this are not read for an id (they are named in `problems`).
pub const MAX_TRACE_FILE: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
pub struct CaseSearchRequest {
    pub query: String,
    /// Search one case only.
    #[serde(default)]
    pub case: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Which text of the case matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchField {
    CaseTitle,
    CaseNotes,
    TraceTitle,
    TraceNote,
    /// Where the saved trace started (transaction, output or address).
    TraceSeed,
    /// The id appears in the data the saved trace read.
    TraceData,
    /// The address or transaction a note is on.
    NoteItem,
    Note,
    FindingTitle,
    FindingObservation,
    FindingAssessment,
    FindingLimitations,
    FindingQuestions,
    /// An address or transaction a finding rests on.
    FindingRecord,
    BookmarkName,
    BookmarkNote,
    /// The address or transaction a bookmark is on.
    BookmarkTarget,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub case_id: String,
    pub case_title: String,
    pub field: SearchField,
    /// What holds the match, in words: "Case notes", "Saved trace t2: …", "Finding f1: …".
    pub place: String,
    /// What it is about in the case, when it is one thing (a saved trace, a lead, a finding,
    /// an address or transaction); none for the case's own title and notes.
    pub target: Option<RecordRef>,
    /// The chain it is on, when it is on one.
    pub chain: Option<Chain>,
    /// The match with some context, whitespace collapsed; `before` and `after` start or end
    /// with "…" where the text goes on.
    pub before: String,
    pub matched: String,
    pub after: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CaseSearchView {
    /// Most recently changed cases first; within a case, in the order of the case page.
    pub hits: Vec<SearchHit>,
    /// Cases searched.
    pub cases: usize,
    /// More hits than `limit`.
    pub truncated: bool,
    /// Whether saved traces' data was searched (the query looks like an id).
    pub searched_trace_data: bool,
    /// Cases or saved traces that could not be read, and so were not searched.
    pub problems: Vec<String>,
}

impl CaseStore {
    pub fn search(&self, req: CaseSearchRequest) -> Result<CaseSearchView> {
        let query = req.query.trim();
        let len = query.chars().count();
        if len < MIN_QUERY {
            return Err(ServiceError::invalid(format!(
                "Type at least {MIN_QUERY} characters to search."
            )));
        }
        if len > MAX_QUERY {
            return Err(ServiceError::invalid(format!(
                "A search is at most {MAX_QUERY} characters."
            )));
        }
        let limit = req.limit.unwrap_or(DEFAULT_HITS).clamp(1, MAX_HITS);
        let (cases, mut problems) = match &req.case {
            Some(id) => (vec![self.read(id)?], Vec::new()),
            None => self.all_cases(),
        };
        let needle = Needle::new(query);
        let id_like = id_like(query);
        let mut hits = Vec::new();
        let mut truncated = false;
        'cases: for case in &cases {
            let mut found = Vec::new();
            search_case(case, &needle, &mut found);
            if id_like {
                self.search_trace_data(case, query, &mut found, &mut problems);
            }
            for h in found {
                if hits.len() == limit {
                    truncated = true;
                    break 'cases;
                }
                hits.push(h);
            }
        }
        Ok(CaseSearchView {
            hits,
            cases: cases.len(),
            truncated,
            searched_trace_data: id_like,
            problems,
        })
    }

    /// Each saved trace whose file holds the id (ASCII, any case). Its seed was already
    /// matched as a field when it is the seed, so a trace is listed once.
    fn search_trace_data(
        &self,
        case: &CaseFile,
        query: &str,
        found: &mut Vec<SearchHit>,
        problems: &mut Vec<String>,
    ) {
        let Ok(dir) = self.case_dir(&case.id) else {
            return;
        };
        for entry in &case.traces {
            let listed = found.iter().any(|h| {
                h.field == SearchField::TraceSeed
                    && h.target
                        == Some(RecordRef::Trace {
                            trace: entry.id.clone(),
                        })
            });
            if listed {
                continue;
            }
            let path = dir.join("traces").join(format!("{}.json", entry.id));
            match std::fs::metadata(&path) {
                Ok(m) if m.len() > MAX_TRACE_FILE => {
                    problems.push(format!(
                        "Saved trace {} of case {} is too large to search ({} MB).",
                        entry.id,
                        case.id,
                        m.len() / (1024 * 1024)
                    ));
                    continue;
                }
                Ok(_) => {}
                Err(e) => {
                    problems.push(format!(
                        "Saved trace {} of case {} could not be read: {e}",
                        entry.id, case.id
                    ));
                    continue;
                }
            }
            match std::fs::read(&path) {
                Ok(bytes) if contains_ascii_ci(&bytes, query.as_bytes()) => found.push(SearchHit {
                    case_id: case.id.clone(),
                    case_title: case.title.clone(),
                    field: SearchField::TraceData,
                    place: format!(
                        "Appears in what saved trace {} read: {}",
                        entry.id, entry.title
                    ),
                    target: Some(RecordRef::Trace {
                        trace: entry.id.clone(),
                    }),
                    chain: Some(entry.chain),
                    before: String::new(),
                    matched: query.to_string(),
                    after: String::new(),
                }),
                Ok(_) => {}
                Err(e) => problems.push(format!(
                    "Saved trace {} of case {} could not be read: {e}",
                    entry.id, case.id
                )),
            }
        }
    }
}

/// Every field of one case, in the order of the case page.
fn search_case(case: &CaseFile, needle: &Needle, out: &mut Vec<SearchHit>) {
    let mut hit = |field, place: String, target: Option<RecordRef>, chain, text: &str| {
        if let Some((before, matched, after)) = needle.find(text) {
            out.push(SearchHit {
                case_id: case.id.clone(),
                case_title: case.title.clone(),
                field,
                place,
                target,
                chain,
                before,
                matched,
                after,
            });
        }
    };
    hit(
        SearchField::CaseTitle,
        "Case name".into(),
        None,
        None,
        &case.title,
    );
    hit(
        SearchField::CaseNotes,
        "Case notes".into(),
        None,
        None,
        &case.notes,
    );
    for f in &case.findings {
        let place = format!("Finding {}: {}", f.id, f.title);
        let target = || {
            Some(RecordRef::Finding {
                finding: f.id.clone(),
            })
        };
        hit(
            SearchField::FindingTitle,
            place.clone(),
            target(),
            None,
            &f.title,
        );
        for (field, text) in [
            (SearchField::FindingObservation, &f.observation),
            (SearchField::FindingAssessment, &f.assessment),
            (SearchField::FindingLimitations, &f.limitations),
            (SearchField::FindingQuestions, &f.questions),
        ] {
            hit(field, place.clone(), target(), None, text);
        }
        for r in &f.records {
            if let Some((chain, id)) = record_id(r) {
                hit(
                    SearchField::FindingRecord,
                    place.clone(),
                    target(),
                    Some(chain),
                    id,
                );
            }
        }
    }
    for t in &case.traces {
        let place = format!("Saved trace {}: {}", t.id, t.title);
        let target = || {
            Some(RecordRef::Trace {
                trace: t.id.clone(),
            })
        };
        hit(
            SearchField::TraceTitle,
            place.clone(),
            target(),
            Some(t.chain),
            &t.title,
        );
        hit(
            SearchField::TraceNote,
            place.clone(),
            target(),
            Some(t.chain),
            &t.note,
        );
        hit(
            SearchField::TraceSeed,
            place,
            target(),
            Some(t.chain),
            &t.seed,
        );
    }
    for b in &case.bookmarks {
        let place = format!("Bookmark “{}”", b.name);
        let target = || Some(b.target.clone());
        let chain = record_id(&b.target).map(|(c, _)| c);
        hit(
            SearchField::BookmarkName,
            place.clone(),
            target(),
            chain,
            &b.name,
        );
        hit(
            SearchField::BookmarkNote,
            place.clone(),
            target(),
            chain,
            &b.note,
        );
        if let Some((chain, id)) = record_id(&b.target) {
            hit(
                SearchField::BookmarkTarget,
                place,
                target(),
                Some(chain),
                id,
            );
        }
    }
    for a in &case.annotations {
        let (what, target) = match a.target {
            AnnotationTarget::Address => (
                "address",
                RecordRef::Address {
                    chain: a.chain,
                    address: a.item.clone(),
                },
            ),
            AnnotationTarget::Transaction => (
                "transaction",
                RecordRef::Transaction {
                    chain: a.chain,
                    txid: a.item.clone(),
                },
            ),
        };
        let place = format!("Note on {what} {}", a.item);
        hit(
            SearchField::NoteItem,
            place.clone(),
            Some(target.clone()),
            Some(a.chain),
            &a.item,
        );
        hit(
            SearchField::Note,
            place,
            Some(target),
            Some(a.chain),
            &a.note,
        );
    }
}

/// The chain and id of an address or transaction record.
fn record_id(r: &RecordRef) -> Option<(Chain, &str)> {
    match r {
        RecordRef::Address { chain, address } => Some((*chain, address)),
        RecordRef::Transaction { chain, txid } => Some((*chain, txid)),
        _ => None,
    }
}

/// A query that looks like an address, a transaction id or an output (`txid:vout`): searched
/// for in saved traces' data too.
fn id_like(q: &str) -> bool {
    q.len() >= MIN_ID_QUERY && q.bytes().all(|b| b.is_ascii_alphanumeric() || b == b':')
}

fn contains_ascii_ci(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && hay.len() >= needle.len()
        && hay
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
}

/// A query, matched without regard to case.
struct Needle {
    folded: Vec<char>,
    ascii: Option<Vec<u8>>,
}

/// A character's lower case where it is one character (`İ` and the like stay as they are).
fn fold(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

impl Needle {
    fn new(q: &str) -> Self {
        Needle {
            folded: q.chars().map(fold).collect(),
            ascii: q
                .is_ascii()
                .then(|| q.bytes().map(|b| b.to_ascii_lowercase()).collect()),
        }
    }

    /// The first match in `text`, with its context.
    fn find(&self, text: &str) -> Option<(String, String, String)> {
        let (start, end) = self.position(text)?;
        let before: String = {
            let head = &text[..start];
            let n = head.chars().count();
            let kept: String = head.chars().skip(n.saturating_sub(CONTEXT)).collect();
            let kept = collapse(&kept);
            if n > CONTEXT {
                format!("…{}", kept.trim_start())
            } else {
                kept
            }
        };
        let after: String = {
            let tail = &text[end..];
            let kept: String = tail.chars().take(CONTEXT).collect();
            let more = tail.chars().nth(CONTEXT).is_some();
            let kept = collapse(&kept);
            if more {
                format!("{}…", kept.trim_end())
            } else {
                kept
            }
        };
        Some((before, collapse(&text[start..end]), after))
    }

    /// Byte range of the first match.
    fn position(&self, text: &str) -> Option<(usize, usize)> {
        if let Some(q) = &self.ascii
            && text.is_ascii()
        {
            let t = text.as_bytes();
            if t.len() < q.len() {
                return None;
            }
            return t
                .windows(q.len())
                .position(|w| w.eq_ignore_ascii_case(q))
                .map(|i| (i, i + q.len()));
        }
        let chars: Vec<(usize, char)> = text.char_indices().map(|(i, c)| (i, fold(c))).collect();
        let n = self.folded.len();
        if chars.len() < n {
            return None;
        }
        (0..=chars.len() - n)
            .find(|&i| {
                chars[i..i + n]
                    .iter()
                    .map(|(_, c)| *c)
                    .eq(self.folded.iter().copied())
            })
            .map(|i| {
                let end = chars.get(i + n).map_or(text.len(), |(b, _)| *b);
                (chars[i].0, end)
            })
    }
}

/// Runs of whitespace (line breaks too) as one space.
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !space {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(c);
            space = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_without_regard_to_case_with_context() {
        let n = Needle::new("BINANCE");
        let (b, m, a) = n.find("Funds went to\nBinance deposit 7").unwrap();
        assert_eq!(
            (b.as_str(), m.as_str(), a.as_str()),
            ("Funds went to ", "Binance", " deposit 7")
        );
        let n = Needle::new("zürich");
        let (b, m, a) = n.find("Bank in ZÜRICH, Switzerland").unwrap();
        assert_eq!(
            (b.as_str(), m.as_str(), a.as_str()),
            ("Bank in ", "ZÜRICH", ", Switzerland")
        );
        assert!(Needle::new("Paris").find("Bank in ZÜRICH").is_none());
        // A letter whose lower case is two letters stays itself, and nothing is cut mid-letter.
        let (b, m, _) = Needle::new("istanbul")
            .find("İstanbul and istanbul")
            .unwrap();
        assert_eq!((b.as_str(), m.as_str()), ("İstanbul and ", "istanbul"));
    }

    #[test]
    fn long_text_is_cut_around_the_match() {
        let text = format!("{} needle {}", "a".repeat(200), "b".repeat(200));
        let (b, m, a) = Needle::new("needle").find(&text).unwrap();
        assert_eq!(m, "needle");
        assert!(b.starts_with('…') && b.chars().count() <= CONTEXT + 1);
        assert!(a.ends_with('…') && a.chars().count() <= CONTEXT + 1);
    }

    #[test]
    fn only_ids_are_searched_in_trace_data() {
        assert!(id_like("bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq"));
        assert!(id_like("0x00000000000000000000000000000000000000aa"));
        assert!(id_like(&format!("{}:1", "f".repeat(64))));
        assert!(!id_like("exchange deposit"));
        assert!(!id_like("bc1qar0s"));
        assert!(contains_ascii_ci(
            b"{\"address\":\"BC1QAR0S\"}",
            b"bc1qar0s"
        ));
        assert!(!contains_ascii_ci(b"short", b"longer needle"));
    }
}
