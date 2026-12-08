//! The user's settings, kept on this computer (`settings.json` in the app's data folder): the
//! Alchemy key Ethereum is read with and the Infura key its facts are verified with
//! (ADR-0023), and the optional TronGrid and Tronscan keys that raise their limits
//! (ADR-0020). A key is never sent to the UI or written to a log; on Linux and macOS the file is readable by its owner only.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, ServiceError};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    /// Alchemy's key: where Ethereum is read from (ADR-0023).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alchemy_key: Option<String>,
    /// Infura's key: Ethereum's second source in "Verify facts" (ADR-0023).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infura_key: Option<String>,
    /// TronGrid's key (optional): sent to api.trongrid.io in a header (ADR-0020).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trongrid_key: Option<String>,
    /// Tronscan's key (optional): sent to apilist.tronscanapi.com in a header (ADR-0020).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tronscan_key: Option<String>,
}

pub struct SettingsStore {
    path: Option<PathBuf>,
}

impl SettingsStore {
    pub fn new(path: Option<PathBuf>) -> Self {
        SettingsStore { path }
    }

    pub fn load(&self) -> Settings {
        let Some(p) = &self.path else {
            return Settings::default();
        };
        let Some(raw) = std::fs::read(p)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        else {
            return Settings::default();
        };
        let s: Settings = serde_json::from_value(raw.clone()).unwrap_or_default();
        // A key of a source the app no longer uses (ADR-0023) is not kept: the file is
        // written again without it.
        let known = ["alchemy_key", "infura_key", "trongrid_key", "tronscan_key"];
        if raw
            .as_object()
            .is_some_and(|o| o.keys().any(|k| !known.contains(&k.as_str())))
        {
            let _ = self.save(&s);
        }
        s
    }

    pub fn save(&self, s: &Settings) -> Result<()> {
        let p = self
            .path
            .as_ref()
            .ok_or_else(|| ServiceError::internal("no user data folder to keep settings in"))?;
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json =
            serde_json::to_vec_pretty(s).map_err(|e| ServiceError::internal(e.to_string()))?;
        write_private(p, &json)?;
        Ok(())
    }
}

/// Replace `path` atomically with a file only its owner can read (Linux, macOS), created
/// so from the start; no backup copy is kept (a removed key must not linger in one).
fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".settings.{}.tmp", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    {
        let mut f = o.open(&tmp)?;
        if let Err(e) = f.write_all(contents).and_then(|_| f.sync_all()) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_kept_owner_only_and_removable() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(Some(dir.path().join("settings.json")));
        assert!(store.load().alchemy_key.is_none());
        store
            .save(&Settings {
                alchemy_key: Some("K".repeat(34)),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            store.load().alchemy_key.as_deref(),
            Some("K".repeat(34).as_str())
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("settings.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        store.save(&Settings::default()).unwrap();
        assert!(store.load().alchemy_key.is_none());
        // No copy of the old key anywhere in the folder.
        for e in std::fs::read_dir(dir.path()).unwrap() {
            let text = std::fs::read_to_string(e.unwrap().path()).unwrap_or_default();
            assert!(!text.contains(&"K".repeat(34)));
        }
    }

    #[test]
    fn keys_of_sources_no_longer_used_are_dropped_from_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let old = "Q".repeat(34);
        std::fs::write(
            &path,
            format!(r#"{{"retired_key":"{old}","alchemy_key":"A"}}"#),
        )
        .unwrap();
        let store = SettingsStore::new(Some(path.clone()));
        assert_eq!(store.load().alchemy_key.as_deref(), Some("A"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&old), "{text}");
        assert!(text.contains("alchemy_key"));
    }
}
