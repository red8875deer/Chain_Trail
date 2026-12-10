use super::*;
use crate::{AppService, ServiceConfig};
use ct_trace::testing::{MemoryBitcoin, addr, tx, txid};
use serde_json::json;

fn store() -> (tempfile::TempDir, CaseStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = CaseStore::new(dir.path().join("cases"));
    (dir, s)
}

fn create(s: &CaseStore, title: &str) -> CaseFile {
    s.create(CaseCreateRequest {
        title: title.into(),
        notes: None,
    })
    .unwrap()
}

/// A real trace from the service (two hops on an in-memory chain) and its request.
async fn btc_trace() -> (Value, Value) {
    let t1 = tx(
        &txid(1),
        100,
        &[(&txid(900), 0, &addr(1), 100_010_000)],
        &[(&addr(2), 100_000_000)],
    );
    let t2 = tx(
        &txid(2),
        101,
        &[(&txid(1), 0, &addr(2), 100_000_000)],
        &[(&addr(3), 99_990_000)],
    );
    let s = AppService::with_provider(
        Box::new(MemoryBitcoin::new([t1, t2])),
        ServiceConfig::default(),
        None,
    )
    .unwrap();
    let request = json!({ "txid": txid(1), "vout": 0, "direction": "forward", "min_sats": 1, "check_addresses": false });
    let view = s
        .btc_trace(TraceRequest::deserialize(&request).unwrap(), &mut |_| {})
        .await
        .unwrap();
    (request, serde_json::to_value(view).unwrap())
}

fn add(s: &CaseStore, id: &str, request: &Value, view: &Value) -> Result<CaseFile> {
    s.add_trace(CaseAddTraceRequest {
        id: id.into(),
        kind: TraceKind::Bitcoin,
        request: request.clone(),
        view: view.clone(),
        view_state: Some(json!({ "lead": 0, "hideBp": 50, "simplify": true, "expanded": [] })),
        title: None,
        note: Some("first look".into()),
    })
}

#[test]
fn create_list_and_edit_notes() {
    let (_d, s) = store();
    assert!(
        s.list().cases.is_empty(),
        "no folder yet: no cases, no error"
    );
    let c = create(&s, "  Exchange hack  ");
    assert_eq!(c.title, "Exchange hack");
    assert!(c.id.len() == 17 && c.id.as_bytes()[4] == b'-', "{}", c.id);
    let other = create(&s, "Second");
    assert_ne!(c.id, other.id);
    let list = s.list();
    assert_eq!(list.cases.len(), 2);
    assert!(list.problems.is_empty());

    // Notes: saved with line breaks as \n.
    let c = s
        .update(CaseUpdateRequest {
            id: c.id.clone(),
            title: None,
            notes: Some("Victim: A\r\nReported 2026-11-01".into()),
            previous_notes: Some(String::new()),
        })
        .unwrap();
    assert_eq!(c.notes, "Victim: A\nReported 2026-11-01");
    assert_eq!(s.get(&c.id).unwrap().notes, c.notes);
    // Another window still had the old (empty) notes: refused, nothing written.
    let e = s
        .update(CaseUpdateRequest {
            id: c.id.clone(),
            title: None,
            notes: Some("overwrite".into()),
            previous_notes: Some(String::new()),
        })
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Conflict);
    assert_eq!(s.get(&c.id).unwrap().notes, c.notes);
    // The previous version of case.json is kept.
    assert!(s.dir().join(&c.id).join("case.json.bak").exists());

    // Titles: required, one line, bounded; notes: no control characters.
    for bad in ["", "   ", "two\nlines", &"x".repeat(MAX_TITLE + 1)] {
        let e = s
            .create(CaseCreateRequest {
                title: bad.into(),
                notes: None,
            })
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::InvalidInput, "{bad:?}");
    }
    let e = s
        .update(CaseUpdateRequest {
            id: c.id.clone(),
            title: None,
            notes: Some("bell \u{7} and \u{202E}reversed".into()),
            previous_notes: None,
        })
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidInput);
    // Scripts that need joiners are fine (Persian uses U+200C).
    s.update(CaseUpdateRequest {
        id: c.id.clone(),
        title: Some("پرونده\u{200C}ها".into()),
        notes: None,
        previous_notes: None,
    })
    .unwrap();
}

#[test]
fn ids_are_folder_names_only() {
    let (_d, s) = store();
    for bad in ["", "..", "../x", "a/b", "a\\b", "A", "-x", &"a".repeat(65)] {
        assert_eq!(
            s.get(bad).unwrap_err().kind,
            ErrorKind::InvalidInput,
            "{bad:?}"
        );
    }
    assert_eq!(
        s.get("2026-01-01-abcdef").unwrap_err().kind,
        ErrorKind::NotFound
    );
    let c = create(&s, "x");
    for bad in ["", "t", "t01", "x1", "t1/../..", "t12345678901"] {
        assert_eq!(
            s.trace(&c.id, bad).unwrap_err().kind,
            ErrorKind::InvalidInput,
            "{bad:?}"
        );
    }
}

#[tokio::test]
async fn saved_traces_are_kept_as_produced() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    let (request, view) = btc_trace().await;
    let c = add(&s, &c.id, &request, &view).unwrap();
    let e = &c.traces[0];
    assert_eq!(e.id, "t1");
    assert_eq!(e.kind, TraceKind::Bitcoin);
    assert_eq!(e.chain, Chain::Bitcoin);
    assert_eq!(e.seed, format!("{}:0", txid(1)));
    assert_eq!(e.seed_amount, "100000000");
    assert_eq!((e.symbol.as_str(), e.decimals), ("BTC", 8));
    assert_eq!(e.leads, 1);
    assert!(!e.partial);
    assert_eq!(e.note, "first look");
    assert!(e.title.starts_with("Forward from "), "{}", e.title);
    // The data record is summarised: chain tip and label data.
    assert_eq!(e.tip_height, Some(101));
    assert_eq!(
        e.label_digest.as_deref(),
        view["data"]["labels"]["digest"].as_str()
    );
    // Reopened exactly as it was saved, with what was on screen.
    let t = s.trace(&c.id, "t1").unwrap();
    assert_eq!(t.view, view);
    assert_eq!(t.request, request);
    assert_eq!(t.view_state.unwrap()["hideBp"], 50);
    assert_eq!(t.case_title, "Case");

    // A result that is not the request's trace is refused, and so is anything else.
    let mut other = request.clone();
    other["txid"] = json!(txid(2));
    assert_eq!(
        add(&s, &c.id, &other, &view).unwrap_err().kind,
        ErrorKind::InvalidInput
    );
    let mut backward = request.clone();
    backward["direction"] = json!("backward");
    assert!(add(&s, &c.id, &backward, &view).is_err());
    assert!(add(&s, &c.id, &request, &json!({ "report": 1 })).is_err());
    let e = s
        .add_trace(CaseAddTraceRequest {
            id: c.id.clone(),
            kind: TraceKind::Account,
            request: request.clone(),
            view: view.clone(),
            view_state: None,
            title: None,
            note: None,
        })
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidInput);
    assert_eq!(s.get(&c.id).unwrap().traces.len(), 1);

    // Notes on the trace, with the same conflict check; the result never changes.
    let c = s
        .update_trace(CaseUpdateTraceRequest {
            id: c.id.clone(),
            trace: "t1".into(),
            title: Some("Main route".into()),
            note: Some("asked Exchange X".into()),
            previous_note: Some("first look".into()),
            view_state: Some(json!({ "lead": 1 })),
        })
        .unwrap();
    assert_eq!(c.traces[0].title, "Main route");
    let e = s
        .update_trace(CaseUpdateTraceRequest {
            id: c.id.clone(),
            trace: "t1".into(),
            title: None,
            note: Some("x".into()),
            previous_note: Some("first look".into()),
            view_state: None,
        })
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Conflict);
    let t = s.trace(&c.id, "t1").unwrap();
    assert_eq!(t.view, view);
    assert_eq!(t.view_state.unwrap()["lead"], 1);
    assert_eq!(t.entry.note, "asked Exchange X");

    // Removed traces are gone, and their numbers are not reused.
    let c = add(&s, &c.id, &request, &view).unwrap();
    assert_eq!(c.traces[1].id, "t2");
    let c = s.remove_trace(&c.id, "t1").unwrap();
    assert_eq!(c.traces.len(), 1);
    assert!(!s.dir().join(&c.id).join("traces/t1.json").exists());
    assert_eq!(s.trace(&c.id, "t1").unwrap_err().kind, ErrorKind::NotFound);
    let c = add(&s, &c.id, &request, &view).unwrap();
    assert_eq!(c.traces[1].id, "t3");
}

#[test]
fn notes_on_addresses_and_transactions() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    let note = |item: &str, target, text: &str, previous: Option<&str>| {
        s.annotate(CaseAnnotateRequest {
            id: c.id.clone(),
            chain: Chain::Bitcoin,
            target,
            item: item.into(),
            note: text.into(),
            previous: previous.map(Into::into),
        })
    };
    let a = "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa";
    let t = note(a, AnnotationTarget::Address, "Victim's wallet", Some("")).unwrap();
    assert_eq!(t.annotations.len(), 1);
    // Written as reports write it: lowercase transaction ids.
    let t = note(
        &txid(5).to_uppercase(),
        AnnotationTarget::Transaction,
        "ransom paid",
        None,
    )
    .unwrap();
    assert_eq!(t.annotations[1].item, txid(5));
    // Changing a note checks what it replaces.
    let e = note(a, AnnotationTarget::Address, "Suspect", Some("")).unwrap_err();
    assert_eq!(e.kind, ErrorKind::Conflict);
    let t = note(
        a,
        AnnotationTarget::Address,
        "Victim's wallet (confirmed)",
        Some("Victim's wallet"),
    )
    .unwrap();
    assert_eq!(t.annotations[0].note, "Victim's wallet (confirmed)");
    // An empty note removes it.
    let t = note(a, AnnotationTarget::Address, "  ", None).unwrap();
    assert_eq!(t.annotations.len(), 1);
    assert_eq!(t.annotations[0].target, AnnotationTarget::Transaction);
    // Not an address of the chain, or not a transaction id: refused.
    assert!(
        note(
            "0x0000000000000000000000000000000000000001",
            AnnotationTarget::Address,
            "x",
            None
        )
        .is_err()
    );
    assert!(note("abc", AnnotationTarget::Transaction, "x", None).is_err());
}

#[test]
fn two_writers_do_not_lose_each_others_notes() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    let threads: Vec<_> = (0..8u32)
        .map(|i| {
            let s = s.clone();
            let id = c.id.clone();
            std::thread::spawn(move || {
                s.annotate(CaseAnnotateRequest {
                    id,
                    chain: Chain::Bitcoin,
                    target: AnnotationTarget::Transaction,
                    item: txid(i),
                    note: format!("note {i}"),
                    previous: None,
                })
                .unwrap();
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(s.get(&c.id).unwrap().annotations.len(), 8);
}

#[tokio::test]
async fn export_and_import() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    s.update(CaseUpdateRequest {
        id: c.id.clone(),
        title: None,
        notes: Some("notes".into()),
        previous_notes: None,
    })
    .unwrap();
    let (request, view) = btc_trace().await;
    add(&s, &c.id, &request, &view).unwrap();
    add(&s, &c.id, &request, &view).unwrap();
    s.remove_trace(&c.id, "t1").unwrap();
    s.annotate(CaseAnnotateRequest {
        id: c.id.clone(),
        chain: Chain::Bitcoin,
        target: AnnotationTarget::Transaction,
        item: txid(1),
        note: "seed".into(),
        previous: None,
    })
    .unwrap();
    let bundle = serde_json::to_value(s.export(&c.id).unwrap()).unwrap();
    assert_eq!(bundle["format"], EXPORT_FORMAT);
    assert_eq!(bundle["traces"].as_array().unwrap().len(), 1);

    // On another computer: a new case with everything in it.
    let (_d2, other) = store();
    let imported = other.import(bundle.clone()).unwrap();
    assert_eq!(imported.title, "Case");
    assert_eq!(imported.notes, "notes");
    assert_eq!(imported.created_at, c.created_at);
    assert_eq!(imported.traces.len(), 1);
    assert_eq!(imported.traces[0].id, "t2", "trace ids are kept");
    assert_eq!(imported.next_trace, 3, "t1 is never reused");
    assert_eq!(imported.annotations[0].note, "seed");
    let t = other.trace(&imported.id, "t2").unwrap();
    assert_eq!(t.view, view);
    assert_eq!(t.request, request);
    // Importing twice gives two cases (never replaces one).
    let again = s.import(bundle.clone()).unwrap();
    assert_ne!(again.id, c.id);
    assert_eq!(s.list().cases.len(), 2);

    // Not an export, a newer format, or a damaged trace: refused, nothing created.
    let (_d3, empty) = store();
    assert!(empty.import(json!({ "format": "something" })).is_err());
    let mut newer = bundle.clone();
    newer["version"] = json!(CASE_VERSION + 1);
    let e = empty.import(newer).unwrap_err();
    assert!(e.message.contains("newer version"), "{}", e.message);
    let mut damaged = bundle.clone();
    damaged["traces"][0]["view"]["report"]["seed"] = json!(format!("{}:0", txid(7)));
    assert!(empty.import(damaged).is_err());
    let mut missing = bundle;
    missing["traces"] = json!([]);
    assert!(empty.import(missing).is_err());
    assert!(empty.list().cases.is_empty());
    assert!(
        std::fs::read_dir(empty.dir())
            .map(|d| d.count())
            .unwrap_or(0)
            == 0
    );
}

#[test]
fn damaged_and_newer_cases_are_reported_not_hidden() {
    let (_d, s) = store();
    let good = create(&s, "Good");
    let bad = create(&s, "Bad");
    let newer = create(&s, "Newer");
    std::fs::write(s.dir().join(&bad.id).join("case.json"), b"{ not json").unwrap();
    let path = s.dir().join(&newer.id).join("case.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["version"] = json!(CASE_VERSION + 1);
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    let list = s.list();
    assert_eq!(list.cases.len(), 1);
    assert_eq!(list.cases[0].id, good.id);
    assert_eq!(list.problems.len(), 2, "{:?}", list.problems);
    assert!(list.problems.iter().any(|p| p.contains("damaged")));
    assert!(list.problems.iter().any(|p| p.contains("newer version")));
    // A case written by a newer version is not changed either.
    assert!(
        s.update(CaseUpdateRequest {
            id: newer.id.clone(),
            title: Some("x".into()),
            notes: None,
            previous_notes: None,
        })
        .is_err()
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap(),
        v
    );
}

#[test]
fn deleted_cases_are_gone() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    s.delete(&c.id).unwrap();
    assert_eq!(s.get(&c.id).unwrap_err().kind, ErrorKind::NotFound);
    assert_eq!(s.delete(&c.id).unwrap_err().kind, ErrorKind::NotFound);
    assert!(s.list().cases.is_empty());
    assert_eq!(std::fs::read_dir(s.dir()).unwrap().count(), 0);
}

/// Every trace the UI was recorded with (real and synthetic) can be saved in a case: the
/// views read as the engine's own types.
#[test]
fn ui_fixture_traces_can_be_saved() {
    let (_d, s) = store();
    let c = create(&s, "Fixtures");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/ui/fixtures");
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.contains("_trace") || !name.ends_with(".json") {
            continue;
        }
        let view: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let r = &view["report"];
        let (kind, request) = match r.get("chain").and_then(Value::as_str) {
            Some(chain) => (
                TraceKind::Account,
                json!({ "chain": chain, "hash": r["seed_tx"], "to": r["seed_to"]["value"], "direction": r["direction"] }),
            ),
            None => (
                TraceKind::Bitcoin,
                json!({ "txid": &r["seed"].as_str().unwrap()[..64], "direction": r["direction"] }),
            ),
        };
        s.add_trace(CaseAddTraceRequest {
            id: c.id.clone(),
            kind,
            request,
            view: view.clone(),
            view_state: None,
            title: None,
            note: None,
        })
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        n += 1;
    }
    assert!(n >= 10, "{n} fixtures");
    let c = s.get(&c.id).unwrap();
    assert!(
        c.traces
            .iter()
            .any(|t| t.chain == Chain::Tron && t.symbol == "USDT")
    );
    assert!(
        c.traces
            .iter()
            .any(|t| t.chain == Chain::Ethereum && t.direction == Direction::Backward)
    );
    assert!(
        c.traces
            .iter()
            .any(|t| t.title.starts_with("Backward on Ethereum from 0x")),
        "{:?}",
        c.traces.iter().map(|t| &t.title).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn workspace_remembers_the_trace_left_open() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    // Never opened: empty, not an error.
    let w = s.workspace(&c.id).unwrap();
    assert_eq!(w.format, WORKSPACE_FORMAT);
    assert!(w.last_trace.is_none() && w.view_state.is_none() && w.updated_at == 0);

    let set = |trace: &str, view: Option<Value>| {
        s.set_workspace(CaseWorkspaceRequest {
            id: c.id.clone(),
            last_trace: trace.into(),
            view_state: view,
        })
    };
    // Only a trace the case holds, and only a plain trace id.
    assert_eq!(set("t1", None).unwrap_err().kind, ErrorKind::NotFound);
    assert_eq!(set("../x", None).unwrap_err().kind, ErrorKind::InvalidInput);

    let (request, view) = btc_trace().await;
    add(&s, &c.id, &request, &view).unwrap();
    add(&s, &c.id, &request, &view).unwrap();
    let screen = json!({ "lead": 1, "hideBp": 0, "simplify": false, "expanded": ["g1"] });
    let w = set("t2", Some(screen.clone())).unwrap();
    assert!(w.updated_at > 0);
    let w = s.workspace(&c.id).unwrap();
    assert_eq!(w.last_trace.as_deref(), Some("t2"));
    assert_eq!(w.view_state, Some(screen));
    // The case itself is not changed by it.
    let before = std::fs::read(s.dir().join(&c.id).join("case.json")).unwrap();
    set("t1", None).unwrap();
    assert_eq!(
        before,
        std::fs::read(s.dir().join(&c.id).join("case.json")).unwrap()
    );

    // Too large a screen state is refused.
    let big = json!({ "x": "a".repeat(MAX_VIEW_STATE + 1) });
    assert_eq!(
        set("t1", Some(big)).unwrap_err().kind,
        ErrorKind::InvalidInput
    );

    // A trace removed since is forgotten.
    s.remove_trace(&c.id, "t1").unwrap();
    let w = s.workspace(&c.id).unwrap();
    assert!(w.last_trace.is_none() && w.view_state.is_none());

    // A damaged or newer workspace file reads as empty; the case still opens.
    let path = s.dir().join(&c.id).join("workspace.json");
    std::fs::write(&path, b"{ not json").unwrap();
    assert!(s.workspace(&c.id).unwrap().last_trace.is_none());
    std::fs::write(
        &path,
        json!({ "format": WORKSPACE_FORMAT, "version": 99, "last_trace": "t2" }).to_string(),
    )
    .unwrap();
    assert!(s.workspace(&c.id).unwrap().last_trace.is_none());
    assert!(s.get(&c.id).is_ok());

    // No such case.
    assert_eq!(
        s.workspace("2026-01-01-ffffff").unwrap_err().kind,
        ErrorKind::NotFound
    );
}

fn finding_req(id: &str, finding: Option<&str>, records: Vec<RecordRef>) -> CaseFindingRequest {
    CaseFindingRequest {
        id: id.into(),
        finding: finding.map(Into::into),
        previous_updated_at: None,
        title: "Possible common control".into(),
        observation: "Three wallets pay the same deposit address.".into(),
        records,
        assessment: "They may belong to one operator.".into(),
        confidence: Some(FindingConfidence::Moderate),
        limitations: "A shared deposit address does not show common ownership.".into(),
        questions: "Ask the exchange.".into(),
    }
}

fn kinds(s: &CaseStore, id: &str) -> Vec<ActivityKind> {
    s.activity(CaseActivityRequest {
        id: id.into(),
        subject: None,
        limit: Some(500),
        skip: None,
    })
    .unwrap()
    .entries
    .iter()
    .rev()
    .map(|e| e.kind)
    .collect()
}

#[tokio::test]
async fn findings_keep_observation_and_assessment_apart_and_their_history() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    let (request, view) = btc_trace().await;
    add(&s, &c.id, &request, &view).unwrap();
    add(&s, &c.id, &request, &view).unwrap();

    let records = vec![
        RecordRef::Address {
            chain: Chain::Bitcoin,
            address: addr(2).to_string(),
        },
        RecordRef::Transaction {
            chain: Chain::Bitcoin,
            txid: txid(1).to_uppercase(),
        },
        RecordRef::Lead {
            trace: "t1".into(),
            lead: 0,
        },
        RecordRef::Trace { trace: "t2".into() },
    ];
    let case = s
        .save_finding(finding_req(&c.id, None, records.clone()))
        .unwrap();
    let f = &case.findings[0];
    assert_eq!(f.id, "f1");
    assert_eq!(case.version, CASE_VERSION);
    assert_eq!(
        f.records[1],
        RecordRef::Transaction {
            chain: Chain::Bitcoin,
            txid: txid(1)
        },
        "normalised as trace reports write it"
    );
    assert_eq!(f.observation, "Three wallets pay the same deposit address.");
    assert_eq!(f.assessment, "They may belong to one operator.");
    assert_eq!(f.confidence, Some(FindingConfidence::Moderate));

    // Records that do not exist, or are not records, are refused.
    let bad = |r: RecordRef| {
        s.save_finding(finding_req(&c.id, None, vec![r]))
            .unwrap_err()
            .kind
    };
    assert_eq!(
        bad(RecordRef::Trace { trace: "t9".into() }),
        ErrorKind::NotFound
    );
    assert_eq!(
        bad(RecordRef::Lead {
            trace: "t1".into(),
            lead: 10_000
        }),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        bad(RecordRef::Finding {
            finding: "f1".into()
        }),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        bad(RecordRef::Address {
            chain: Chain::Bitcoin,
            address: "not an address".into()
        }),
        ErrorKind::InvalidInput
    );
    let mut untitled = finding_req(&c.id, None, vec![]);
    untitled.title = "  ".into();
    assert!(s.save_finding(untitled).is_err());

    // A change made from an older copy is refused; one from the current copy is kept, with
    // the version it replaced in the log.
    let mut stale = finding_req(&c.id, Some("f1"), records.clone());
    stale.previous_updated_at = Some(f.updated_at + 99);
    stale.assessment = "Changed".into();
    assert_eq!(s.save_finding(stale).unwrap_err().kind, ErrorKind::Conflict);
    let mut edit = finding_req(&c.id, Some("f1"), records.clone());
    edit.previous_updated_at = Some(f.updated_at);
    edit.assessment = "They probably belong to one operator.".into();
    edit.confidence = None;
    let case = s.save_finding(edit).unwrap();
    assert!(case.findings[0].updated_at > f.updated_at);
    let history = s
        .activity(CaseActivityRequest {
            id: c.id.clone(),
            subject: Some("finding:f1".into()),
            limit: None,
            skip: None,
        })
        .unwrap();
    assert_eq!(history.total, 2);
    assert_eq!(history.entries[0].kind, ActivityKind::FindingChanged);
    let before: Finding =
        serde_json::from_value(history.entries[0].previous.clone().unwrap()).unwrap();
    assert_eq!(before.assessment, "They may belong to one operator.");
    assert_eq!(before.confidence, Some(FindingConfidence::Moderate));

    // A saved trace removed: the finding keeps its reference (shown as gone), and can still be
    // edited with it; a new reference to it is refused.
    s.remove_trace(&c.id, "t2").unwrap();
    let case = s.get(&c.id).unwrap();
    assert!(
        case.findings[0]
            .records
            .contains(&RecordRef::Trace { trace: "t2".into() })
    );
    let mut keep = finding_req(&c.id, Some("f1"), records.clone());
    keep.title = "Renamed".into();
    assert!(s.save_finding(keep).is_ok());
    assert_eq!(
        s.save_finding(finding_req(
            &c.id,
            None,
            vec![RecordRef::Trace { trace: "t2".into() }]
        ))
        .unwrap_err()
        .kind,
        ErrorKind::NotFound
    );

    // Bookmarks: on a finding and an address; the same thing twice is refused.
    let bm = |name: &str, target: RecordRef| {
        s.add_bookmark(CaseBookmarkRequest {
            id: c.id.clone(),
            name: name.into(),
            target,
            note: String::new(),
        })
    };
    bm(
        "The finding",
        RecordRef::Finding {
            finding: "f1".into(),
        },
    )
    .unwrap();
    let case = bm(
        "Deposit address",
        RecordRef::Address {
            chain: Chain::Bitcoin,
            address: addr(3).to_string(),
        },
    )
    .unwrap();
    assert_eq!(case.bookmarks.len(), 2);
    assert_eq!(case.bookmarks[1].id, "b2");
    assert!(
        bm(
            "Again",
            RecordRef::Address {
                chain: Chain::Bitcoin,
                address: addr(3).to_string()
            }
        )
        .is_err()
    );
    s.remove_bookmark(CaseBookmarkIdRequest {
        id: c.id.clone(),
        bookmark: "b2".into(),
    })
    .unwrap();

    // Removing the finding keeps its last version in the log; ids are never reused.
    s.remove_finding(CaseFindingIdRequest {
        id: c.id.clone(),
        finding: "f1".into(),
    })
    .unwrap();
    let case = s.save_finding(finding_req(&c.id, None, vec![])).unwrap();
    assert_eq!(case.findings[0].id, "f2");
    assert_eq!(
        case.bookmarks[0].target,
        RecordRef::Finding {
            finding: "f1".into()
        },
        "a bookmark on a removed finding stays, shown as gone"
    );

    assert_eq!(
        kinds(&s, &c.id),
        vec![
            ActivityKind::CaseCreated,
            ActivityKind::TraceSaved,
            ActivityKind::TraceSaved,
            ActivityKind::FindingAdded,
            ActivityKind::FindingChanged,
            ActivityKind::TraceRemoved,
            ActivityKind::FindingChanged,
            ActivityKind::BookmarkAdded,
            ActivityKind::BookmarkAdded,
            ActivityKind::BookmarkRemoved,
            ActivityKind::FindingRemoved,
            ActivityKind::FindingAdded,
        ]
    );
    // Without a subject, earlier versions are not sent, only whether there is one.
    let all = s
        .activity(CaseActivityRequest {
            id: c.id.clone(),
            subject: None,
            limit: Some(3),
            skip: Some(1),
        })
        .unwrap();
    assert_eq!(all.entries.len(), 3);
    assert_eq!(all.total, 12);
    assert_eq!(all.entries[0].kind, ActivityKind::FindingRemoved);
    assert!(all.entries[0].restorable && all.entries[0].previous.is_none());
}

#[test]
fn notes_keep_their_earlier_versions_and_the_ui_logs_only_reports() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    let notes = |text: &str| {
        s.update(CaseUpdateRequest {
            id: c.id.clone(),
            title: None,
            notes: Some(text.into()),
            previous_notes: None,
        })
        .unwrap()
    };
    notes("first");
    notes("second");
    notes("second"); // unchanged: not logged
    let h = s
        .activity(CaseActivityRequest {
            id: c.id.clone(),
            subject: Some("notes".into()),
            limit: None,
            skip: None,
        })
        .unwrap();
    assert_eq!(h.total, 2);
    assert_eq!(h.entries[0].previous, Some(json!("first")));
    assert_eq!(h.entries[1].previous, Some(json!("")));

    let note = |text: &str| {
        s.annotate(CaseAnnotateRequest {
            id: c.id.clone(),
            chain: Chain::Bitcoin,
            target: AnnotationTarget::Address,
            item: addr(1).to_string(),
            note: text.into(),
            previous: None,
        })
        .unwrap()
    };
    note("victim");
    note("victim's wallet");
    note("");
    let subject = format!("note:bitcoin:address:{}", addr(1));
    let h = s
        .activity(CaseActivityRequest {
            id: c.id.clone(),
            subject: Some(subject),
            limit: None,
            skip: None,
        })
        .unwrap();
    let k: Vec<_> = h.entries.iter().map(|e| e.kind).collect();
    assert_eq!(
        k,
        vec![
            ActivityKind::NoteRemoved,
            ActivityKind::NoteChanged,
            ActivityKind::NoteWritten
        ]
    );
    assert_eq!(h.entries[0].previous, Some(json!("victim's wallet")));

    // The UI logs a report it saved; it cannot write other kinds of entry.
    s.log(CaseLogRequest {
        id: c.id.clone(),
        kind: ActivityKind::ReportMade,
        text: "Case report saved (PDF)".into(),
    })
    .unwrap();
    assert!(
        s.log(CaseLogRequest {
            id: c.id.clone(),
            kind: ActivityKind::TraceSaved,
            text: "x".into(),
        })
        .is_err()
    );

    // A damaged line is counted, never hides the rest.
    let path = s.dir().join(&c.id).join("activity.jsonl");
    let mut text = std::fs::read(&path).unwrap();
    text.extend_from_slice(b"{ cut by a power lo");
    std::fs::write(&path, text).unwrap();
    let all = s
        .activity(CaseActivityRequest {
            id: c.id.clone(),
            subject: None,
            limit: None,
            skip: None,
        })
        .unwrap();
    assert_eq!(all.damaged, 1);
    assert_eq!(all.entries[0].kind, ActivityKind::ReportMade);
}

#[tokio::test]
async fn findings_and_bookmarks_travel_with_an_export() {
    let (_d, s) = store();
    let c = create(&s, "Case");
    let (request, view) = btc_trace().await;
    add(&s, &c.id, &request, &view).unwrap();
    add(&s, &c.id, &request, &view).unwrap();
    s.save_finding(finding_req(
        &c.id,
        None,
        vec![RecordRef::Lead {
            trace: "t2".into(),
            lead: 0,
        }],
    ))
    .unwrap();
    s.add_bookmark(CaseBookmarkRequest {
        id: c.id.clone(),
        name: "Lead".into(),
        target: RecordRef::Lead {
            trace: "t2".into(),
            lead: 0,
        },
        note: "look again".into(),
    })
    .unwrap();
    s.remove_trace(&c.id, "t1").unwrap();
    let bundle = serde_json::to_value(s.export(&c.id).unwrap()).unwrap();
    assert_eq!(bundle["version"], json!(CASE_VERSION));

    let (_d2, other) = store();
    let imported = other.import(bundle.clone()).unwrap();
    assert_eq!(imported.findings, s.get(&c.id).unwrap().findings);
    assert_eq!(imported.bookmarks, s.get(&c.id).unwrap().bookmarks);
    assert_eq!((imported.next_finding, imported.next_bookmark), (2, 2));
    assert_eq!(
        kinds(&other, &imported.id),
        vec![ActivityKind::CaseImported]
    );

    // A finding resting on another finding, or a malformed address, is refused.
    let mut bad = bundle.clone();
    bad["case"]["findings"][0]["records"] = json!([{ "kind": "finding", "finding": "f1" }]);
    assert!(other.import(bad).is_err());
    let mut bad = bundle;
    bad["case"]["bookmarks"][0]["target"] =
        json!({ "kind": "address", "chain": "bitcoin", "address": "nope" });
    assert!(other.import(bad).is_err());
}

#[test]
fn version_1_cases_open_and_are_written_as_version_2() {
    let (_d, s) = store();
    let c = create(&s, "Old");
    let path = s.dir().join(&c.id).join("case.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for k in ["findings", "bookmarks", "next_finding", "next_bookmark"] {
        v.as_object_mut().unwrap().remove(k);
    }
    v["version"] = json!(1);
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    let old = s.get(&c.id).unwrap();
    assert!(old.findings.is_empty() && old.next_finding == 1);
    let case = s.save_finding(finding_req(&c.id, None, vec![])).unwrap();
    assert_eq!(case.version, 2);
    assert_eq!(case.findings[0].id, "f1");
}

fn search(
    s: &CaseStore,
    query: &str,
    case: Option<&str>,
    limit: Option<usize>,
) -> Result<CaseSearchView> {
    s.search(CaseSearchRequest {
        query: query.into(),
        case: case.map(Into::into),
        limit,
    })
}

#[tokio::test]
async fn search_finds_text_and_ids_across_cases_and_says_where() {
    let (_d, s) = store();
    let (request, view) = btc_trace().await;
    let a = create(&s, "Colonial ransom");
    add(&s, &a.id, &request, &view).unwrap();
    s.annotate(CaseAnnotateRequest {
        id: a.id.clone(),
        chain: Chain::Bitcoin,
        target: AnnotationTarget::Address,
        item: addr(3).to_string(),
        note: "Deposit at\nBinance, per subpoena".into(),
        previous: None,
    })
    .unwrap();
    let mut f = finding_req(
        &a.id,
        None,
        vec![RecordRef::Lead {
            trace: "t1".into(),
            lead: 0,
        }],
    );
    f.title = "Funds reached BINANCE".into();
    s.save_finding(f).unwrap();
    s.add_bookmark(CaseBookmarkRequest {
        id: a.id.clone(),
        name: "Peel start".into(),
        target: RecordRef::Address {
            chain: Chain::Bitcoin,
            address: addr(2).to_string(),
        },
        note: String::new(),
    })
    .unwrap();
    let b = create(&s, "Second case");
    s.update(CaseUpdateRequest {
        id: b.id.clone(),
        title: None,
        notes: Some("Binance answered on 3 May.".into()),
        previous_notes: None,
    })
    .unwrap();

    // Words: every case (the most recently changed first: both changed this second here, so
    // by id), each hit naming its case and place, in the order of the case page.
    let v = search(&s, "binance", None, None).unwrap();
    assert_eq!(v.cases, 2);
    assert!(!v.searched_trace_data);
    let of = |title: &str| -> Vec<SearchField> {
        v.hits
            .iter()
            .filter(|h| h.case_title == title)
            .map(|h| h.field)
            .collect()
    };
    assert_eq!(
        of("Colonial ransom"),
        [SearchField::FindingTitle, SearchField::Note]
    );
    assert_eq!(of("Second case"), [SearchField::CaseNotes]);
    let note = v
        .hits
        .iter()
        .find(|h| h.field == SearchField::Note)
        .unwrap();
    assert_eq!(
        (note.before.as_str(), note.matched.as_str()),
        ("Deposit at ", "Binance")
    );
    assert_eq!(note.chain, Some(Chain::Bitcoin));
    assert_eq!(
        note.target,
        Some(RecordRef::Address {
            chain: Chain::Bitcoin,
            address: addr(3).to_string()
        })
    );
    let finding = v
        .hits
        .iter()
        .find(|h| h.field == SearchField::FindingTitle)
        .unwrap();
    assert_eq!(
        finding.target,
        Some(RecordRef::Finding {
            finding: "f1".into()
        })
    );

    // An id: the note and bookmark on it, the trace it started from, and the traces whose
    // data holds it (each trace once).
    let v = search(&s, &addr(2).to_string(), None, None).unwrap();
    assert!(v.searched_trace_data);
    let fields: Vec<SearchField> = v.hits.iter().map(|h| h.field).collect();
    assert_eq!(
        fields,
        [SearchField::BookmarkTarget, SearchField::TraceData]
    );
    assert_eq!(
        v.hits[1].target,
        Some(RecordRef::Trace { trace: "t1".into() })
    );
    let v = search(&s, &txid(1).to_uppercase(), None, None).unwrap();
    let fields: Vec<SearchField> = v.hits.iter().map(|h| h.field).collect();
    assert_eq!(fields, [SearchField::TraceSeed]);
    let v = search(&s, &txid(2), None, None).unwrap();
    let fields: Vec<SearchField> = v.hits.iter().map(|h| h.field).collect();
    assert_eq!(fields, [SearchField::TraceData]);
    assert!(search(&s, &txid(77), None, None).unwrap().hits.is_empty());

    // One case only; a limit says when there was more; too short a query is refused.
    let v = search(&s, "binance", Some(&b.id), None).unwrap();
    assert_eq!((v.cases, v.hits.len()), (1, 1));
    let v = search(&s, "binance", None, Some(1)).unwrap();
    assert!(v.truncated && v.hits.len() == 1);
    assert_eq!(
        search(&s, " b ", None, None).unwrap_err().kind,
        ErrorKind::InvalidInput
    );

    // A case that cannot be read is named, not silently skipped.
    std::fs::write(s.dir.join(&b.id).join("case.json"), "{").unwrap();
    let v = search(&s, "binance", None, None).unwrap();
    assert_eq!(v.cases, 1);
    assert_eq!(v.problems.len(), 1);
}
