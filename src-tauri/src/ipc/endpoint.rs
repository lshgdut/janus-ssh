use crate::error::AppError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// File name inside the run directory.
pub const ENDPOINT_FILE: &str = "engine.json";

/// Temp file used for the atomic write. Lives next to the endpoint file so
/// the rename stays within one filesystem (and is therefore atomic).
pub const TMP_FILE: &str = ".engine.json.tmp";

/// Endpoint file format version.
pub const ENDPOINT_VERSION: u32 = 1;

/// Where a running engine can be reached, and how to authenticate to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Endpoint {
    pub version: u32,
    pub pid: u32,
    /// `"gui"` or `"daemon"`.
    pub role: String,
    /// `"unix"` or `"tcp"`.
    pub transport: String,
    /// Socket path or `host:port`.
    pub addr: String,
    /// Auth token — must be presented in the `Hello` frame.
    pub token: String,
    pub started_at: DateTime<Utc>,
}

impl Endpoint {
    pub fn path(run_dir: &Path) -> PathBuf {
        run_dir.join(ENDPOINT_FILE)
    }

    /// Write the endpoint file, creating `run_dir` with 0700 if needed.
    ///
    /// Atomic: the content is written to a sibling temp file and renamed over
    /// the target. A reader that polls for the file's *existence* (the CLI
    /// does, per spec §4.3) must never observe a half-written file — it would
    /// parse as a decode error and the caller would treat a live engine as
    /// absent, delete the endpoint file and start a second daemon.
    pub fn write(&self, run_dir: &Path) -> Result<(), AppError> {
        std::fs::create_dir_all(run_dir).map_err(|e| AppError::Io {
            path: run_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        set_dir_permissions(run_dir)?;

        let path = Self::path(run_dir);
        // The temp file must live in the *same directory* as the target:
        // `rename` is only atomic within a single filesystem.
        let tmp_path = run_dir.join(TMP_FILE);
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| AppError::Encode {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;

        // Any early return has to take the temp file with it — a leftover
        // `.engine.json.tmp` is litter that the next write would truncate
        // anyway.
        if let Err(e) = write_tmp_file(&tmp_path, &bytes) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }

        // The rename carries the temp file's 0600 mode over to the target.
        std::fs::rename(&tmp_path, &path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_path);
            AppError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            }
        })?;
        Ok(())
    }

    pub fn read(run_dir: &Path) -> Result<Endpoint, AppError> {
        let path = Self::path(run_dir);
        let data = std::fs::read(&path).map_err(|e| AppError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        let endpoint: Endpoint = serde_json::from_slice(&data).map_err(|e| AppError::Decode {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        if endpoint.version != ENDPOINT_VERSION {
            // 版本太新要和 IO 错误分开 —— CLI 得靠它区分"引擎版本太新"和
            // "没有引擎"，否则会报出误导性的 engine busy。
            // 版本太旧是两回事：那是旧引擎留下的文件，两种情况不能混为一谈。
            return Err(if endpoint.version > ENDPOINT_VERSION {
                AppError::SchemaVersionTooNew {
                    found: endpoint.version as i32,
                    supported: ENDPOINT_VERSION as i32,
                }
            } else {
                AppError::SchemaVersionTooOld {
                    found: endpoint.version as i32,
                    supported: ENDPOINT_VERSION as i32,
                }
            });
        }
        Ok(endpoint)
    }

    /// Delete the endpoint file. A missing file is not an error; anything
    /// else is reported — a file we could not remove would be read back as a
    /// live engine.
    pub fn remove(run_dir: &Path) -> Result<(), AppError> {
        let path = Self::path(run_dir);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AppError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            }),
        }
    }
}

/// Remove an engine's registration — the endpoint file and the socket.
///
/// The endpoint file is what tells the CLI that an engine is running, and
/// the socket is where it connects. Both belong to the engine alone: the
/// caller has to hold the engine lock, so nobody can have taken them over
/// (spec §4.2).
///
/// A missing file is not an error — there is nothing left to remove.
pub fn remove_registration(run_dir: &Path) -> Result<(), AppError> {
    let endpoint = Endpoint::remove(run_dir);
    let socket = remove_socket(run_dir);
    endpoint.and(socket)
}

/// Remove the engine socket — a missing socket is not an error.
fn remove_socket(run_dir: &Path) -> Result<(), AppError> {
    let path = run_dir.join(crate::ipc::SOCKET_FILE);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(AppError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        }),
    }
}

#[cfg(unix)]
fn set_dir_permissions(path: &Path) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map_err(|e| {
        AppError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        }
    })
}

#[cfg(not(unix))]
fn set_dir_permissions(_path: &Path) -> Result<(), AppError> {
    Ok(())
}

/// Write the endpoint content to the temp file, private and durable.
///
/// The file is created with mode 0600 (not chmod-ed afterwards) — the token
/// must never be world-readable, not even for the microseconds between
/// `open` and `chmod`.
fn write_tmp_file(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| AppError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    file.write_all(bytes).map_err(|e| AppError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    file.sync_all().map_err(|e| AppError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })?;
    // fchmod on the open handle — the path form is subject to a rename race
    // between open and chmod. The mode of a newly created file is masked by
    // the process umask, and an already existing file keeps its old mode —
    // pin it to 0600 either way.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| AppError::Io {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_endpoint() -> Endpoint {
        Endpoint {
            version: ENDPOINT_VERSION,
            pid: 4242,
            role: "gui".into(),
            transport: "unix".into(),
            addr: "/tmp/engine.sock".into(),
            token: "deadbeef".into(),
            started_at: Utc::now(),
        }
    }

    #[test]
    fn removing_a_registration_removes_the_endpoint_and_the_socket() {
        // The GUI does this on its way out — leaving the endpoint file
        // behind would make the CLI believe an engine is running.
        let dir = tempfile::tempdir().unwrap();
        sample_endpoint().write(dir.path()).unwrap();
        let socket = dir.path().join(crate::ipc::SOCKET_FILE);
        std::fs::write(&socket, b"").unwrap();

        remove_registration(dir.path()).unwrap();

        assert!(!Endpoint::path(dir.path()).exists());
        assert!(!socket.exists());
    }

    #[test]
    fn removing_a_registration_that_is_not_there_is_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        remove_registration(dir.path()).unwrap();
    }
}
