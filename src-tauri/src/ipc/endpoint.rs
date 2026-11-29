use crate::error::AppError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// File name inside the run directory.
pub const ENDPOINT_FILE: &str = "engine.json";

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
    pub fn write(&self, run_dir: &Path) -> Result<(), AppError> {
        std::fs::create_dir_all(run_dir).map_err(|e| AppError::Io {
            path: run_dir.display().to_string(),
            reason: e.to_string(),
        })?;
        set_dir_permissions(run_dir)?;

        let path = Self::path(run_dir);
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| AppError::Encode {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        write_private(&path, &bytes)?;
        Ok(())
    }

    pub fn read(run_dir: &Path) -> Result<Endpoint, AppError> {
        let path = Self::path(run_dir);
        let data = std::fs::read(&path).map_err(|e| AppError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        serde_json::from_slice(&data).map_err(|e| AppError::Decode {
            path: path.display().to_string(),
            reason: e.to_string(),
        })
    }

    /// Delete the endpoint file. Missing file is not an error.
    pub fn remove(run_dir: &Path) {
        let _ = std::fs::remove_file(Self::path(run_dir));
    }
}

/// Write the endpoint file so that it is never readable by anyone but its
/// owner.
///
/// The file carries the auth token: whoever can read it can drive the engine.
/// Creating it with the final mode (instead of writing first and chmod-ing
/// afterwards) closes the window in which the token would be world-readable.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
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

    // The mode of a newly created file is masked by the process umask, and an
    // already existing file keeps its old mode — pin it to 0600 either way.
    set_file_permissions(path)?;

    file.write_all(bytes).map_err(|e| AppError::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    })
}

#[cfg(unix)]
fn set_file_permissions(path: &Path) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
        AppError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        }
    })
}

#[cfg(not(unix))]
fn set_file_permissions(_path: &Path) -> Result<(), AppError> {
    // Windows: rely on the token for authentication (see spec §5.4).
    Ok(())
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
