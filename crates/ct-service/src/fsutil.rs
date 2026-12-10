//! Safe writes of the user's own files (labels, case files): atomic replacement with a
//! backup, and a lock file so two writers (two windows, the app and the CLI) never lose each
//! other's changes.

use std::path::{Path, PathBuf};

use crate::error::{Result, ServiceError};

/// Write `contents` to `path` so that readers see the old file or the new one, never half
/// of one: a temporary file in the same folder, synced, then renamed over it. The previous
/// version is kept as `<name>.bak`.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    // Unique per write, not only per process: two threads never share a temporary file.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    {
        let mut f = std::fs::File::create(&tmp)?;
        if let Err(e) = f.write_all(contents.as_ref()).and_then(|_| f.sync_all()) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    if path.exists() {
        let _ = std::fs::copy(path, dir.join(format!("{name}.bak")));
    }
    retry_denied(|| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    // The rename itself is kept through a power cut only once the folder is synced (Unix;
    // Windows has no handle for it and makes renames durable by itself).
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// How often, and how far apart, a step Windows refused is tried again: one second in all.
const DENIED_TRIES: u32 = 20;
const DENIED_WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// Windows refuses to replace, create or delete a file that another program holds open at
/// that moment ("Access is denied", or a sharing violation): a virus scanner or indexer
/// reading what was just written, or a file just deleted whose last handle is not closed yet.
/// It is free a moment later, so such a step is tried again for up to a second before the
/// refusal is reported. Elsewhere "permission denied" means what it says and is reported at
/// once.
fn retry_denied<T>(step: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    retry_while(step, held_by_another, DENIED_TRIES, DENIED_WAIT)
}

/// Runs `step` until it succeeds, fails with an error `again` does not accept, or has been
/// tried `tries` more times after the first; the last error is the one returned.
fn retry_while<T>(
    mut step: impl FnMut() -> std::io::Result<T>,
    again: impl Fn(&std::io::Error) -> bool,
    tries: u32,
    wait: std::time::Duration,
) -> std::io::Result<T> {
    let mut tried = 0;
    loop {
        match step() {
            Err(e) if tried < tries && again(&e) => {
                tried += 1;
                std::thread::sleep(wait);
            }
            done => return done,
        }
    }
}

/// Whether an error is Windows' refusal of a file in use (see `retry_denied`).
fn held_by_another(e: &std::io::Error) -> bool {
    /// `ERROR_SHARING_VIOLATION`: Windows' other answer for a file another program has open.
    const SHARING_VIOLATION: i32 = 32;
    cfg!(windows)
        && (e.kind() == std::io::ErrorKind::PermissionDenied
            || e.raw_os_error() == Some(SHARING_VIOLATION))
}

/// Holds a lock file while a file is read, changed and written. A lock left by a crash is
/// taken over after 30 seconds.
pub(crate) struct FileLock(PathBuf);

impl FileLock {
    /// Takes `lock` (waiting up to 5 seconds); `busy` is the message when it stays taken.
    pub(crate) fn acquire(lock: PathBuf, busy: &str) -> Result<Self> {
        for _ in 0..100 {
            // A lock just released can still be on its way out on Windows: creating it is
            // then refused rather than "already exists" (`retry_denied`).
            match retry_denied(|| {
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&lock)
            }) {
                Ok(_) => return Ok(FileLock(lock)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&lock)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(30));
                    if stale {
                        let _ = std::fs::remove_file(&lock);
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(ServiceError::internal(busy))
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // A lock that could not be removed would hold every writer off until it is stale.
        let _ = retry_denied(|| std::fs::remove_file(&self.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};
    use std::time::Duration;

    fn denied() -> Error {
        Error::from(ErrorKind::PermissionDenied)
    }

    fn is_denied(e: &Error) -> bool {
        e.kind() == ErrorKind::PermissionDenied
    }

    #[test]
    fn a_refused_step_is_tried_again_until_it_goes_through() {
        let mut calls = 0;
        let out = retry_while(
            || {
                calls += 1;
                if calls < 3 { Err(denied()) } else { Ok(calls) }
            },
            is_denied,
            20,
            Duration::ZERO,
        );
        assert_eq!(out.unwrap(), 3);
    }

    #[test]
    fn a_step_refused_every_time_reports_the_refusal() {
        let mut calls = 0;
        let out: std::io::Result<()> = retry_while(
            || {
                calls += 1;
                Err(denied())
            },
            is_denied,
            20,
            Duration::ZERO,
        );
        assert_eq!(out.unwrap_err().kind(), ErrorKind::PermissionDenied);
        // The first try and twenty more: it ends.
        assert_eq!(calls, 21);
    }

    #[test]
    fn any_other_error_is_reported_at_once() {
        let mut calls = 0;
        let out: std::io::Result<()> = retry_while(
            || {
                calls += 1;
                Err(Error::from(ErrorKind::NotFound))
            },
            is_denied,
            20,
            Duration::ZERO,
        );
        assert_eq!(out.unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(calls, 1);
    }

    /// Only Windows refuses a file in use this way: elsewhere "permission denied" is a real
    /// lack of permission (a read-only folder) and must not be waited on.
    #[test]
    fn only_windows_refusals_of_a_file_in_use_are_waited_on() {
        assert_eq!(held_by_another(&denied()), cfg!(windows));
        assert_eq!(
            held_by_another(&Error::from_raw_os_error(32)),
            cfg!(windows)
        );
        assert!(!held_by_another(&Error::from(ErrorKind::NotFound)));
        assert!(!held_by_another(&Error::from(ErrorKind::AlreadyExists)));
    }

    #[test]
    fn a_write_replaces_the_file_and_keeps_the_previous_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("case.json");
        write_atomic(&path, "one").unwrap();
        write_atomic(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("case.json.bak")).unwrap(),
            "one"
        );
        // No temporary file is left behind.
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_lock_is_exclusive_and_free_again_once_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("case.lock");
        let held = FileLock::acquire(lock.clone(), "busy").unwrap();
        assert!(lock.exists());
        drop(held);
        assert!(!lock.exists());
        // Many writers at once: each gets it in turn, none is refused, never two together.
        let holders = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let lock = lock.clone();
                let holders = holders.clone();
                std::thread::spawn(move || {
                    use std::sync::atomic::Ordering::SeqCst;
                    for _ in 0..5 {
                        let held = FileLock::acquire(lock.clone(), "busy").unwrap();
                        assert_eq!(holders.fetch_add(1, SeqCst), 0);
                        std::thread::yield_now();
                        assert_eq!(holders.fetch_sub(1, SeqCst), 1);
                        drop(held);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert!(!lock.exists());
    }
}
