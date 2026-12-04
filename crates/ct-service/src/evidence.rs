//! The facts a trace read, kept so they can be verified (ADR-0016): in memory for the traces
//! of this app run, and in the case folder for saved traces.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use ct_trace::account::testing::AccountRecording;
use ct_trace::testing::Recording;
use serde::{Deserialize, Serialize};

/// `format` of an evidence file.
pub const EVIDENCE_FORMAT: &str = "chaintrail-evidence";
/// Traces of this run whose evidence is kept in memory (the oldest are dropped).
const KEEP: usize = 16;

/// Everything a trace read from its data source.
#[derive(Debug, Clone)]
pub enum Evidence {
    Bitcoin { recording: Recording },
    Account { recording: AccountRecording },
}

/// The file: one plain field per kind. (An internally tagged or flattened layout would make
/// serde buffer the content, which cannot hold the u128 amounts of address summaries.)
#[derive(Serialize, Deserialize)]
struct EvidenceFile {
    format: String,
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bitcoin: Option<Recording>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<AccountRecording>,
}

impl Evidence {
    pub fn to_file(&self) -> Vec<u8> {
        let (bitcoin, account) = match self {
            Evidence::Bitcoin { recording } => (Some(recording.clone()), None),
            Evidence::Account { recording } => (None, Some(recording.clone())),
        };
        serde_json::to_vec(&EvidenceFile {
            format: EVIDENCE_FORMAT.into(),
            version: 1,
            bitcoin,
            account,
        })
        .unwrap_or_default()
    }

    pub fn from_file(bytes: &[u8]) -> Result<Self, String> {
        let f: EvidenceFile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if f.format != EVIDENCE_FORMAT {
            return Err(format!("not an evidence file ({})", f.format));
        }
        match (f.bitcoin, f.account) {
            (Some(recording), None) => Ok(Evidence::Bitcoin { recording }),
            (None, Some(recording)) => Ok(Evidence::Account { recording }),
            _ => Err("an evidence file holds exactly one recording".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_files_keep_large_amounts() {
        // Address summaries carry u128 amounts (found by a live check: a layout that serde
        // buffers could not read them back).
        let a = ct_core::Address::parse(
            ct_core::Chain::Bitcoin,
            "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa",
        )
        .unwrap();
        let mut recording = Recording::default();
        recording.summaries.insert(
            a.to_string(),
            ct_core::AddressSummary {
                address: a,
                tx_count: 1,
                received_outputs: 1,
                received: u128::from(u64::MAX) * 1_000,
                spent_outputs: 0,
                spent: 0,
                unconfirmed_tx_count: 0,
                unconfirmed_delta: 0,
            },
        );
        recording.tip_height = Some(978_000);
        let file = Evidence::Bitcoin { recording }.to_file();
        let Evidence::Bitcoin { recording } = Evidence::from_file(&file).unwrap() else {
            panic!("kind changed");
        };
        assert_eq!(
            recording.summaries.values().next().unwrap().received,
            u128::from(u64::MAX) * 1_000
        );
        assert_eq!(recording.tip_height, Some(978_000));
        assert!(Evidence::from_file(br#"{"format":"other","version":1}"#).is_err());
    }
}

#[derive(Default)]
pub struct EvidenceStore {
    items: Mutex<VecDeque<(String, Arc<Evidence>)>>,
    next: Mutex<u64>,
}

impl EvidenceStore {
    /// Keep a trace's evidence; its id goes into the trace's record.
    pub fn put(&self, e: Evidence) -> String {
        let n = {
            let mut n = self.next.lock().unwrap_or_else(|e| e.into_inner());
            *n += 1;
            *n
        };
        let id = format!("e{}-{n}", crate::now_secs());
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        items.push_back((id.clone(), Arc::new(e)));
        while items.len() > KEEP {
            items.pop_front();
        }
        id
    }

    pub fn get(&self, id: &str) -> Option<Arc<Evidence>> {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, e)| e.clone())
    }
}
