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
use std::path::Path;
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
#[derive(Debug)]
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
    /// **The endpoint file is only deleted when nothing is listening on the
    /// socket** — never merely because reading it failed, and never because
    /// the handshake broke. A version mismatch, a permission error or a peer
    /// that hung up mid-handshake means an engine *is* (or was) there;
    /// deleting its registration would make a live engine undiscoverable.
    pub async fn open_existing() -> Result<Option<EngineLink>, AppError> {
        Self::open_existing_with_protocol(crate::ipc::PROTOCOL_VERSION).await
    }

    /// Try to connect to a running engine, speaking a given protocol
    /// version.
    ///
    /// The version is a parameter so the "the engine speaks another
    /// version" case is reachable from a test — the CLI itself always
    /// speaks the current one, so a mismatch is the *engine's* rejection.
    ///
    /// The error classification is the heart of this function:
    ///
    /// | what happened | endpoint file | the caller may write the files |
    /// |---|---|---|
    /// | no endpoint file | — | yes (there is no engine) |
    /// | the endpoint file cannot be read (version too new/too old, IO) | **kept** | no |
    /// | the transport is not one this build speaks | **kept** | no |
    /// | nothing is listening on the socket (refused, or the socket is gone) | **removed** (stale) | yes |
    /// | the handshake broke (the peer hung up, or the read/write failed) | **kept** | no |
    /// | the connection could not even be tried (`EMFILE`, `EACCES`, …) | **kept** | no |
    /// | the engine is there but refused us (wrong token, protocol mismatch) | **kept** | no |
    ///
    /// The three "engine is there" rows are the ones that used to be
    /// swallowed: treating a *rejection* as "the engine is gone" deleted a
    /// live engine's registration and then wrote the profile files behind
    /// its back — two writers, a silent fork (spec §4.2).
    ///
    /// Only the "nothing is listening" row may delete the registration. It
    /// is also the only row that says anything at all about the engine's
    /// liveness: a broken handshake or a refused file descriptor proves
    /// that the peer was there a moment ago, not that it is gone.
    pub async fn open_existing_with_protocol(
        protocol: u32,
    ) -> Result<Option<EngineLink>, AppError> {
        let run_dir = app_paths::run_dir();

        // "No engine has ever run" is decided by the file's *presence*, not by
        // matching an error string — `Endpoint::read`'s IO error carries the OS
        // message, whose wording differs per platform.
        if registration(&run_dir) == Registration::Absent {
            return Ok(None);
        }

        // A version mismatch (`AppError::SchemaVersionTooNew`) or a genuine IO
        // error propagates — the caller should say "engine version too new",
        // not "no engine".
        let endpoint = crate::ipc::endpoint::Endpoint::read(&run_dir)?;

        // An endpoint this build cannot speak to is not a *dead* engine: the
        // engine wrote the file, it just is not reachable over this
        // transport. The registration stays — removing it would make a live
        // engine undiscoverable — and the caller must not write.
        if endpoint.transport != "unix" {
            return Err(unreachable_engine(&format!(
                "unsupported transport: {}",
                endpoint.transport
            )));
        }

        match connect(&endpoint, protocol).await {
            Ok(client) => Ok(Some(EngineLink { client, endpoint })),
            // The engine is gone: nothing is listening on that address any
            // more — the socket was removed, or the connection was refused.
            // The endpoint file is stale; remove it so the next probe does
            // not keep retrying a dead address (spec §4.2).
            //
            // This is the **only** failure that allows the removal. Every
            // other one may describe an engine that is still running.
            Err(AppError::EngineNotListening { .. }) => {
                // Best-effort: if we cannot remove it, the next run will try
                // again and fail to connect — same outcome.
                let _ = crate::ipc::endpoint::Endpoint::remove(&run_dir);
                Ok(None)
            }
            // The connection came up but the handshake did not finish: the
            // peer hung up on us, or the write/read failed. The peer was
            // alive a moment ago — a half-open handshake says nothing about
            // its liveness. Its registration is **kept** and the error
            // propagates: the caller must not fall back to writing the files
            // directly, that would leave the engine's memory and the CLI's
            // disk as two writers.
            Err(AppError::Io { path, reason }) => Err(unreachable_engine(&format!(
                "the handshake with the engine failed ({path}): {reason}"
            ))),
            // We could not even try to connect (`EMFILE`, `EACCES`, a full
            // backlog, …). The engine may well be running — we are the ones
            // who are stuck. Same rule: keep the registration, refuse to
            // write.
            Err(e @ AppError::EngineUnreachable { .. }) => Err(e),
            // The engine is *there* and turned us away — a wrong token or a
            // protocol version it does not speak (`kind` is "InvalidToken" or
            // "ProtocolMismatch"). Its registration is **not** stale:
            // deleting it would make a live engine undiscoverable for every
            // other client. The error propagates — the caller must not fall
            // back to writing the files directly, that would leave the
            // engine's memory and the CLI's disk as two writers.
            Err(AppError::Remote {
                kind,
                message,
                detail,
            }) => Err(AppError::Remote {
                kind,
                message: format!("the engine is running but refused the connection: {message}"),
                detail,
            }),
            // Anything else (a frame we cannot decode, for instance) means
            // the peer is there but not talking our language. Same rule:
            // keep the registration, refuse to write.
            Err(e) => Err(e),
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
    protocol: u32,
) -> Result<crate::ipc::client::IpcClient, AppError> {
    use crate::ipc::client::IpcClient;
    use std::path::PathBuf;

    IpcClient::connect_unix_with_protocol(
        &PathBuf::from(&endpoint.addr),
        &endpoint.token,
        protocol,
    )
    .await
}

/// A handle to a running engine — the non-Unix stub.
///
/// The socket transport does not exist on this platform yet (spec §5.1
/// describes a TCP fallback that is not implemented), so the CLI cannot
/// reach an engine at all.
///
/// `Debug` is derived here exactly like on Unix: `Writer` holds an
/// `EngineLink`, so the day somebody derives `Debug` on `Writer` (or on
/// anything else holding one), the Windows build must not fall over with
/// "`EngineLink` doesn't implement `Debug`".
#[cfg(not(unix))]
#[derive(Debug)]
pub struct EngineLink {
    _private: (),
}

#[cfg(not(unix))]
impl EngineLink {
    /// `Ok(None)` when no engine has registered itself — the caller may work
    /// on the files directly.
    ///
    /// An **error** when an engine *has* registered itself: this build
    /// cannot talk to it, so writing the files would leave the engine's
    /// memory and the CLI's disk as two writers (spec §4.2). "Cannot reach
    /// the engine" is not "there is no engine".
    pub async fn open_existing() -> Result<Option<EngineLink>, AppError> {
        match registration(&app_paths::run_dir()) {
            Registration::Absent => Ok(None),
            Registration::Present => {
                Err(unreachable_engine("this platform has no IPC transport"))
            }
        }
    }

    /// Never reached — [`EngineLink::open_existing`] never returns a link.
    pub async fn call(&mut self, method: &str, _params: Value) -> Result<Value, AppError> {
        Err(AppError::Io {
            path: "<ipc>".into(),
            reason: format!("no IPC transport on this platform: {method}"),
        })
    }
}

/// Connect to the engine, starting a headless daemon if nobody owns it.
///
/// The daemon is the same binary running in `serve` mode — it reuses the
/// exact same engine, so a tunnel started through it behaves identically to
/// a tunnel started from the GUI (spec §4.3).
///
/// **Only for the commands that need a live engine.** A command that can
/// answer from the files alone (`tunnel status` without an engine, `tunnel
/// stop` of something that is not running) must not call this: starting a
/// daemon to report "nothing is running" is exactly the kind of surprise
/// a script does not expect.
#[cfg(unix)]
pub async fn ensure_engine() -> Result<EngineLink, AppError> {
    if let Some(link) = EngineLink::open_existing().await? {
        return Ok(link);
    }
    spawn_daemon().await
}

/// There is no transport to reach an engine over on this platform, so
/// there is no daemon to start either.
#[cfg(not(unix))]
pub async fn ensure_engine() -> Result<EngineLink, AppError> {
    Err(unreachable_engine("this platform has no IPC transport"))
}

/// Start `janus-ssh serve` detached and wait for it to come up.
///
/// The daemon is the same binary: `current_exe` resolves symlinks, so a
/// user who invoked `/usr/local/bin/janus-ssh` gets *that* binary's daemon,
/// not a different one.
#[cfg(unix)]
async fn spawn_daemon() -> Result<EngineLink, AppError> {
    let exe = daemon_executable()?;

    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("serve")
        .stdin(std::process::Stdio::null())
        // The daemon has no terminal — its output goes to the log file, so
        // that a failure is visible instead of vanishing into /dev/null.
        .stdout(log_output())
        .stderr(log_output())
        // The daemon outlives this process — it must not be killed when
        // the `Child` handle is dropped.
        .kill_on_drop(false);

    // Detach from the terminal: a **new session**, with no controlling
    // terminal and no process group of its own to be signalled with.
    //
    // `setsid` has to run in the child — between `fork` and `exec` — which
    // is what `pre_exec` is for. `process_group(0)` would only give the
    // daemon a new *process group*: it would still sit in the terminal's
    // session and keep the terminal as its controlling terminal.
    //
    // SAFETY: `setsid` is a single syscall that allocates nothing, so it
    // is safe to call in the child between `fork` and `exec`.
    unsafe {
        cmd.pre_exec(|| {
            // SAFETY: `setsid` is async-signal-safe.
            if crate::posix::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let mut child = cmd.spawn().map_err(|e| AppError::EngineSpawnFailed {
        reason: e.to_string(),
    })?;

    // Wait for the daemon to register itself and start accepting
    // connections (spec §4.3).
    let deadline = std::time::Instant::now() + DAEMON_START_TIMEOUT;
    loop {
        match EngineLink::open_existing().await {
            Ok(Some(link)) => return Ok(link),
            // Not up yet — keep waiting.
            Ok(None) => {}
            // The daemon is there but turned us away. Retrying will not
            // change that — and a daemon that is *running* means the
            // command can go through it.
            Err(e) => return Err(e),
        }
        // The daemon died on the way up (the lock is taken, the data
        // directory is broken, …). Waiting for the timeout would only
        // make the failure slower to report.
        if let Some(status) = child.try_wait().map_err(|e| AppError::EngineSpawnFailed {
            reason: e.to_string(),
        })? {
            // **A dead daemon is not necessarily a failed start.** Two
            // `tunnel start`s racing: the loser's daemon dies on the
            // engine lock, while the winner's daemon is registering
            // itself right now. The engine *is* coming up — so look for
            // it once more before calling the start a failure.
            match wait_for_engine(DAEMON_RACE_TIMEOUT).await {
                Ok(Some(link)) => return Ok(link),
                // The engine is there but turned us away — a better
                // answer than "the daemon exited".
                Err(e) => return Err(e),
                Ok(None) => {}
            }
            return Err(AppError::EngineSpawnFailed {
                reason: format!("the daemon exited immediately ({status})"),
            });
        }
        if std::time::Instant::now() >= deadline {
            return Err(AppError::EngineSpawnFailed {
                reason: format!("timeout after {}s", DAEMON_START_TIMEOUT.as_secs()),
            });
        }
        tokio::time::sleep(DAEMON_POLL_INTERVAL).await;
    }
}

/// Wait for an engine to show up — the answer to "our daemon died, but
/// is somebody else's coming up?".
///
/// `Ok(None)` when no engine appeared within the timeout; an **error**
/// when there is one but it cannot be reached — the caller has to tell
/// that apart from "there is no engine".
#[cfg(unix)]
async fn wait_for_engine(timeout: Duration) -> Result<Option<EngineLink>, AppError> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match EngineLink::open_existing().await {
            Ok(Some(link)) => return Ok(Some(link)),
            // Not up yet — keep waiting.
            Ok(None) => {}
            Err(e) => return Err(e),
        }
        if std::time::Instant::now() >= deadline {
            return Ok(None);
        }
        tokio::time::sleep(DAEMON_POLL_INTERVAL).await;
    }
}

/// The environment variable that overrides the daemon's executable.
///
/// The daemon is normally the same binary in `serve` mode. The override
/// exists so that a test can point the CLI at a stub instead of
/// re-executing the test binary itself.
///
/// **It has to be an absolute path to a file that exists.** The daemon is
/// started detached — a new session, no terminal, and it outlives the
/// CLI — so an override that pointed at a relative path, or at nothing at
/// all, would start something unexpected (or nothing) and leave the CLI
/// waiting for a daemon that is never going to register itself.
pub const DAEMON_BIN_ENV: &str = "JANUS_SSH_DAEMON_BIN";

/// The executable the daemon is started from.
#[cfg(unix)]
fn daemon_executable() -> Result<std::path::PathBuf, AppError> {
    match std::env::var(DAEMON_BIN_ENV) {
        Ok(path) if !path.trim().is_empty() => {
            let path = std::path::PathBuf::from(path.trim());
            if !path.is_absolute() {
                return Err(AppError::EngineSpawnFailed {
                    reason: format!(
                        "{DAEMON_BIN_ENV} must be an absolute path: {}",
                        path.display()
                    ),
                });
            }
            if !path.is_file() {
                return Err(AppError::EngineSpawnFailed {
                    reason: format!(
                        "{DAEMON_BIN_ENV} does not point at a file: {}",
                        path.display()
                    ),
                });
            }
            Ok(path)
        }
        _ => std::env::current_exe().map_err(|e| AppError::EngineSpawnFailed {
            reason: format!("cannot locate the executable: {e}"),
        }),
    }
}

/// Where the daemon's stdout and stderr go: the log file.
#[cfg(unix)]
fn log_output() -> std::process::Stdio {
    let path = app_paths::app_data_dir().join(crate::logging::DAEMON_LOG_FILE);
    match crate::logging::open_log_file(&path) {
        Ok(file) => std::process::Stdio::from(file),
        // No log file — the daemon's raw output goes nowhere, but the
        // `tracing` events it writes itself still do.
        Err(_) => std::process::Stdio::null(),
    }
}

/// How long to wait for a freshly started daemon to register itself.
#[cfg(unix)]
const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(5);

/// How long to look for an engine after the daemon we started died.
///
/// **The race:** two `tunnel start`s at the same time. The loser starts
/// a daemon that dies on the engine lock, while the winner's daemon is
/// registering itself. The engine is coming up either way — a second
/// of looking is enough to tell the two apart.
#[cfg(unix)]
const DAEMON_RACE_TIMEOUT: Duration = Duration::from_secs(1);

/// How often to look for the daemon's endpoint file while waiting.
#[cfg(unix)]
const DAEMON_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Whether an engine has registered itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Registration {
    /// No engine has ever run — there is no endpoint file.
    Absent,
    /// An engine wrote its endpoint file. It may be running, or it may have
    /// died and left the file behind — only a connection can tell.
    Present,
}

/// Look for an engine's registration in `run_dir`.
///
/// The endpoint file *is* the registration: the engine writes it when it
/// starts. Split out from the platform paths so both share one decision —
/// and so it can be tested on every platform.
fn registration(run_dir: &Path) -> Registration {
    if crate::ipc::endpoint::Endpoint::path(run_dir).exists() {
        Registration::Present
    } else {
        Registration::Absent
    }
}

/// The error for "an engine is running, but this build cannot reach it".
///
/// One wording for one situation: the CLI must refuse to write the profiles
/// when it cannot talk to the engine that owns them (spec §4.2).
fn unreachable_engine(reason: &str) -> AppError {
    AppError::EngineUnreachable {
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Write an endpoint file — the way an engine registers itself.
    fn write_registration(run_dir: &Path) {
        std::fs::create_dir_all(run_dir).unwrap();
        std::fs::write(
            crate::ipc::endpoint::Endpoint::path(run_dir),
            br#"{"version":1}"#,
        )
        .unwrap();
    }

    #[test]
    fn no_endpoint_file_means_no_engine_has_run() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(registration(dir.path()), Registration::Absent);
    }

    #[test]
    fn an_endpoint_file_means_an_engine_registered_itself() {
        // The file's *presence* is the registration. Whether the engine is
        // still alive is a different question — only a connection answers
        // that one.
        let dir = tempfile::tempdir().unwrap();
        write_registration(dir.path());
        assert_eq!(registration(dir.path()), Registration::Present);
    }

    #[test]
    fn an_unreachable_engine_is_its_own_error() {
        // The CLI has to be able to say "the engine is there, I just cannot
        // reach it" — and refuse to write the profiles. One wording, one
        // kind, whatever the platform.
        let err = unreachable_engine("this platform has no IPC transport");
        assert_eq!(err.kind(), "EngineUnreachable");
        assert!(
            err.to_string().contains("cannot be reached"),
            "got: {err}"
        );
        assert!(
            err.to_string().contains("no IPC transport"),
            "got: {err}"
        );
    }
}
