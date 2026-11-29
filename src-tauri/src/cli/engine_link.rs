//! Locating the running engine.
//!
//! The CLI never touches the tunnel engine directly. It talks to whichever
//! process owns the engine (the GUI app or the headless daemon) over local
//! IPC. When nobody owns it, the CLI either operates on the JSON files
//! directly (configuration commands) or spawns a daemon (tunnel commands).

use crate::app_paths;
use crate::error::AppError;
use crate::ipc::lock::EngineLock;
use serde_json::Value;
use std::time::Duration;

/// Acquire the engine lock, blocking up to `timeout`.
///
/// Used before writing to disk directly: if we cannot take the lock, an
/// engine is running and we must go through IPC instead (spec §4.2).
pub async fn acquire_write_lock(timeout: Duration) -> Result<EngineLock, AppError> {
    let run_dir = app_paths::run_dir();
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match EngineLock::try_acquire(&run_dir) {
            Ok(lock) => return Ok(lock),
            // Contended — an engine owns the lock. Wait and try again.
            Err(AppError::LockUnavailable { .. }) => {
                if std::time::Instant::now() >= deadline {
                    tracing::debug!("the engine lock is still held after the timeout");
                    return Err(AppError::LockUnavailable {
                        resource: "engine busy — another janus-ssh engine is running".to_string(),
                    });
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            // A real I/O failure — waiting will not help.
            Err(e) => return Err(e),
        }
    }
}

/// A handle to a running engine.
#[cfg(unix)]
pub struct EngineLink {
    /// The connected client.
    pub client: crate::ipc::client::IpcClient,
    /// Where the engine can be reached.
    pub endpoint: crate::ipc::endpoint::Endpoint,
}

#[cfg(unix)]
impl EngineLink {
    /// Try to connect to a running engine.
    ///
    /// Returns `Ok(None)` when no engine is running (no endpoint file, or the
    /// engine died and left a stale file behind).
    ///
    /// **The endpoint file is only deleted after a *connection* failure** —
    /// never merely because reading it failed. A version mismatch or a
    /// permission error means an engine *is* there; deleting its registration
    /// would make a live engine undiscoverable.
    pub async fn open_existing() -> Result<Option<EngineLink>, AppError> {
        let run_dir = app_paths::run_dir();

        // "No engine has ever run" is decided by the file's *presence*, not by
        // matching an error string — `Endpoint::read`'s IO error carries the OS
        // message, whose wording differs per platform.
        if !crate::ipc::endpoint::Endpoint::path(&run_dir).exists() {
            return Ok(None);
        }

        // A version mismatch (`AppError::SchemaVersionTooNew`) or a genuine IO
        // error propagates — the caller should say "engine version too new",
        // not "no engine".
        let endpoint = crate::ipc::endpoint::Endpoint::read(&run_dir)?;

        match connect(&endpoint).await {
            Ok(client) => Ok(Some(EngineLink { client, endpoint })),
            // The endpoint file is stale — the engine is gone.
            Err(_) => {
                // Best-effort: if we cannot remove it, the next run will try
                // again and fail to connect — same outcome.
                let _ = crate::ipc::endpoint::Endpoint::remove(&run_dir);
                Ok(None)
            }
        }
    }

    /// Invoke a method on the engine.
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, AppError> {
        self.client.call(method, params).await
    }
}

/// Connect to the engine described by `endpoint`.
#[cfg(unix)]
async fn connect(
    endpoint: &crate::ipc::endpoint::Endpoint,
) -> Result<crate::ipc::client::IpcClient, AppError> {
    use crate::ipc::client::IpcClient;
    use std::path::PathBuf;

    match endpoint.transport.as_str() {
        "unix" => IpcClient::connect_unix(&PathBuf::from(&endpoint.addr), &endpoint.token).await,
        other => Err(AppError::Io {
            path: "<ipc>".into(),
            reason: format!("unsupported transport: {other}"),
        }),
    }
}

/// A handle to a running engine — the non-Unix stub.
///
/// The socket transport does not exist on this platform yet (spec §5.1
/// describes a TCP fallback that is not implemented), so there is never an
/// engine to connect to and the CLI always works on the files directly.
#[cfg(not(unix))]
pub struct EngineLink {
    _private: (),
}

#[cfg(not(unix))]
impl EngineLink {
    /// Always `Ok(None)` — there is no engine to reach.
    pub async fn open_existing() -> Result<Option<EngineLink>, AppError> {
        Ok(None)
    }

    /// Never reached — [`EngineLink::open_existing`] never returns a link.
    pub async fn call(&mut self, method: &str, _params: Value) -> Result<Value, AppError> {
        Err(AppError::Io {
            path: "<ipc>".into(),
            reason: format!("no IPC transport on this platform: {method}"),
        })
    }
}
