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

/// The message to show when the engine lock is already held.
///
/// The lock itself is the proof that somebody owns the engine; the
/// endpoint file is the only record of *who* — it carries the pid and the
/// role. The two roles need different advice: a daemon can be stopped
/// from a terminal, another window has to be closed by the user.
///
/// **No endpoint file means the lock holder is not an engine that
/// registered itself.** That is usually another CLI command holding the
/// write lock for the length of that command — and there is no daemon to
/// stop. The message says what is actually true instead of pointing at a
/// command that cannot help.
pub fn busy_message(run_dir: &Path) -> String {
    if !crate::ipc::endpoint::Endpoint::path(run_dir).exists() {
        return "another janus-ssh process is already using the engine data.\n\
                Wait for the other command to finish, or quit the other janus-ssh process."
            .to_string();
    }
    match crate::ipc::endpoint::Endpoint::read(run_dir) {
        Ok(endpoint) => match endpoint.role.as_str() {
            crate::ipc::role::DAEMON => format!(
                "another janus-ssh engine is already running (daemon pid {}).\n\
                 Run `janus-ssh daemon stop` first.",
                endpoint.pid
            ),
            crate::ipc::role::GUI => format!(
                "another janus-ssh window is already running (pid {}).\n\
                 Quit the other window first.",
                endpoint.pid
            ),
            other => format!(
                "another janus-ssh engine is already running ({other} pid {}).\n\
                 Quit the other janus-ssh process.",
                endpoint.pid
            ),
        },
        // The registration is there but cannot be read — the engine is
        // there, its identity is not. Say that, and do not name a command
        // that may not be the one to run.
        Err(_) => "another janus-ssh engine is already running, but its registration could not be read.\n\
                   Quit the other janus-ssh process."
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::endpoint::{Endpoint, ENDPOINT_VERSION};

    /// Register an engine the way an engine registers itself.
    fn write_registration(run_dir: &Path, role: &str, pid: u32) {
        Endpoint {
            version: ENDPOINT_VERSION,
            pid,
            role: role.to_string(),
            transport: "unix".to_string(),
            addr: run_dir.join("engine.sock").display().to_string(),
            token: "token".to_string(),
            started_at: chrono::Utc::now(),
        }
        .write(run_dir)
        .unwrap();
    }

    #[test]
    fn the_daemon_that_holds_the_lock_is_named_with_its_pid() {
        let dir = tempfile::tempdir().unwrap();
        write_registration(dir.path(), crate::ipc::role::DAEMON, 48213);

        let message = busy_message(dir.path());

        assert!(message.contains("daemon pid 48213"), "got: {message}");
        assert!(
            message.contains("`janus-ssh daemon stop`"),
            "got: {message}"
        );
    }

    #[test]
    fn another_window_is_not_stopped_with_a_terminal_command() {
        let dir = tempfile::tempdir().unwrap();
        write_registration(dir.path(), crate::ipc::role::GUI, 1234);

        let message = busy_message(dir.path());

        assert!(message.contains("pid 1234"), "got: {message}");
        // `daemon stop` would not help — the engine is the window itself.
        assert!(
            !message.contains("janus-ssh daemon stop"),
            "got: {message}"
        );
    }

    #[test]
    fn a_missing_registration_does_not_point_at_a_daemon_that_is_not_there() {
        let dir = tempfile::tempdir().unwrap();

        let message = busy_message(dir.path());

        assert!(
            message.contains("another janus-ssh process is already using the engine data"),
            "got: {message}"
        );
        // There is no daemon to stop — the lock holder is most likely
        // another CLI command that holds the write lock while it runs.
        assert!(
            !message.contains("janus-ssh daemon stop"),
            "got: {message}"
        );
        assert!(message.contains("Wait for the other command"), "got: {message}");
    }

    #[test]
    fn an_unreadable_registration_does_not_point_at_a_daemon_either() {
        let dir = tempfile::tempdir().unwrap();
        // The file is there, but it is not a registration.
        std::fs::write(crate::ipc::endpoint::Endpoint::path(dir.path()), b"not json").unwrap();

        let message = busy_message(dir.path());

        assert!(
            message.contains("could not be read"),
            "got: {message}"
        );
        assert!(
            !message.contains("janus-ssh daemon stop"),
            "got: {message}"
        );
    }
}
