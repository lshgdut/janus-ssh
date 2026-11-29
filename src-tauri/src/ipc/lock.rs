use crate::error::AppError;
use fs2::FileExt;
use std::fs::{File, OpenOptions};
use std::path::Path;

/// Lock file name inside the run directory.
pub const LOCK_FILE: &str = "engine.lock";

/// Exclusive engine ownership.
///
/// Only one process may own the engine at a time. `flock` (Unix) /
/// `LockFileEx` (Windows) is released automatically when the process dies, so
/// there is no stale-lock problem.
#[derive(Debug)]
pub struct EngineLock {
    file: File,
}

impl EngineLock {
    /// Try to become the engine owner without blocking.
    pub fn try_acquire(run_dir: &Path) -> Result<EngineLock, AppError> {
        std::fs::create_dir_all(run_dir).map_err(|e| AppError::Io {
            path: run_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        // The run directory holds the endpoint file (and, later, the socket).
        // It must be private from the moment it exists — the socket bind in
        // Task 6 happens after the lock is taken, so a world-readable
        // directory would be exposed for that whole window (spec §5.4).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(run_dir, std::fs::Permissions::from_mode(0o700)).map_err(
                |e| AppError::Io {
                    path: run_dir.display().to_string(),
                    reason: e.to_string(),
                },
            )?;
        }
        let path = run_dir.join(LOCK_FILE);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| AppError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;

        // Name the trait method explicitly: `file_lock` is still an unstable
        // std feature, but if it is ever stabilized then
        // `file.try_lock_exclusive()` would silently resolve to the inherent
        // std method — and that one reports a held lock as `Ok(false)` instead
        // of as an error. `FileExt::try_lock_exclusive` always errors.
        match FileExt::try_lock_exclusive(&file) {
            Ok(()) => Ok(EngineLock { file }),
            Err(e) if is_lock_contended(&e) => Err(AppError::LockUnavailable {
                resource: path.display().to_string(),
            }),
            Err(e) => Err(AppError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            }),
        }
    }
}

/// Whether `err` is the "the lock is already held" error.
///
/// `fs2` reports contention with the platform's own error: `EWOULDBLOCK`
/// (Unix) or `ERROR_LOCK_VIOLATION` (Windows, OS error 33). Rust's Windows
/// `decode_error_kind` has no arm for 33, so it decodes as
/// `ErrorKind::Uncategorized` — matching on `ErrorKind::WouldBlock` would
/// therefore never fire on Windows, and a contended lock would surface as a
/// generic I/O error instead of `LockUnavailable`. Compare the raw OS error
/// against `fs2`'s own notion of contention instead.
fn is_lock_contended(err: &std::io::Error) -> bool {
    match (
        err.raw_os_error(),
        fs2::lock_contended_error().raw_os_error(),
    ) {
        (Some(actual), Some(expected)) => actual == expected,
        _ => false,
    }
}

impl Drop for EngineLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}
