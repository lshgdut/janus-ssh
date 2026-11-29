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
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                Err(AppError::LockUnavailable {
                    resource: path.display().to_string(),
                })
            }
            Err(e) => Err(AppError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            }),
        }
    }
}

impl Drop for EngineLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}
