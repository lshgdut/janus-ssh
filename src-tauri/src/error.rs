use serde::{Deserialize, Serialize};

/// Unified application error type — mirrors `AppError` from the Swift engine.
///
/// All Service methods return `Result<T, AppError>`. Tauri commands map
/// `AppError → String` for IPC transport (frontend sees flat error strings).
#[derive(Debug, thiserror::Error, Serialize, Deserialize, Clone)]
#[serde(tag = "type", content = "data")]
pub enum AppError {
    // Domain
    #[error("profile not found: {id}")]
    ProfileNotFound { id: String },

    #[error("profile name already in use: {name}")]
    DuplicateProfileName { name: String },

    #[error("project not found: {id}")]
    ProjectNotFound { id: String },

    #[error("project name already in use: {name}")]
    DuplicateProjectName { name: String },

    /// A profile name matched more than one profile — the CLI cannot tell
    /// which one the user meant.
    ///
    /// Distinct from [`AppError::ProfileNotFound`] on purpose: "not found" is
    /// a runtime error (exit code 1), "ambiguous" is a usage error (exit
    /// code 2). The CLI branches on the variant, never on the message text.
    #[error("profile name is ambiguous: {name} (matches: {candidates})")]
    AmbiguousProfileName { name: String, candidates: String },

    #[error("local port {port} is used by another profile")]
    CrossProfileLocalPortConflict { port: u16, owner_profile_id: String },

    /// The profile is disabled — `behavior.enabled` is false.
    ///
    /// The engine skips a disabled profile *silently*, so the CLI has to
    /// raise this itself: reporting "started" for a tunnel that was never
    /// started would be a lie (spec §7.2).
    #[error("profile \"{name}\" is disabled")]
    ProfileDisabled { name: String },

    /// The tunnel is already running.
    ///
    /// Starting it a second time would orphan the first ssh process: the
    /// engine bumps its generation counter, and the first observation task
    /// then drops every event from the original process — the ssh process
    /// outlives its supervision (spec §7.2, risk R8).
    ///
    /// `pid` is the ssh process's pid. A running tunnel always has one.
    #[error("profile \"{name}\" is already running (pid {pid})")]
    ProfileAlreadyRunning { name: String, pid: i32 },

    #[error("SSH host '{alias}' not in ~/.ssh/config")]
    SshHostUnknown { alias: String },

    /// There is no SSH config to read.
    ///
    /// A different answer from [`AppError::SshHostUnknown`]: that one says
    /// "the config does not have that name", this one says "there is no
    /// config" — the machine has no `~/.ssh/config` to ask.
    #[error("no SSH config found at {path}")]
    SshConfigMissing { path: String },

    /// The environment has no `HOME`, so `~` has nothing to expand
    /// against and no SSH config can be found.
    #[error("HOME is not set, so there is no SSH config to read")]
    SshHomeUnset,

    #[error("Failed to resolve SSH host '{alias}': {reason}")]
    SshConfigResolutionFailed { alias: String, reason: String },

    #[error("SSH authentication failed for '{alias}'")]
    AuthenticationFailed { alias: String },

    #[error("SSH host '{alias}' unreachable: {reason}")]
    NetworkUnreachable { alias: String, reason: String },

    // Lifecycle
    #[error("/usr/bin/ssh not found")]
    SshBinaryNotFound,

    #[error("SSH spawn failed: {underlying}")]
    SshSpawnFailed { underlying: String },

    #[error("SSH exited: code={code:?}, signal={signal:?}, reason={reason:?}")]
    SshExited {
        code: Option<i32>,
        signal: Option<i32>,
        reason: Option<String>,
    },

    /// The tunnel did not come up.
    ///
    /// The ssh process **was** spawned, but it died before the tunnel could
    /// be called started — the local port is taken, the host refuses the
    /// key, the binary is broken. The engine watched the process go and
    /// recorded why; the CLI reports that reason instead of claiming a
    /// success that is not (spec §8).
    ///
    /// `reason` is the engine's own wording — it is what the user needs to
    /// see ("ssh exited: code=Some(255) signal=None"), so it is passed on
    /// as it is.
    #[error("tunnel \"{name}\" failed to start: {reason}")]
    TunnelStartFailed { name: String, reason: String },

    /// The tunnel did not stop in time.
    ///
    /// `stop` promises that the ssh process is gone when it returns. When
    /// that promise cannot be kept the engine says so — a stop that reports
    /// success while the process is still running is a lie the CLI would
    /// pass on to a script.
    ///
    /// `profile_ids` names **every** tunnel that did not stop, separated
    /// by commas: the user has to know which ones are still running
    /// (spec §7.2).
    #[error("these tunnels did not stop within {timeout_ms}ms: {profile_ids}")]
    TunnelStopTimeout { profile_ids: String, timeout_ms: u64 },

    // Persistence
    #[error("I/O error at {path}: {reason}")]
    Io { path: String, reason: String },

    #[error("Decode error at {path}: {reason}")]
    Decode { path: String, reason: String },

    #[error("Encode error at {path}: {reason}")]
    Encode { path: String, reason: String },

    #[error("Config file is from a newer version (found: {found}, supported: {supported})")]
    SchemaVersionTooNew { found: i32, supported: i32 },

    #[error("Config file is too old (found: {found}, supported: {supported})")]
    SchemaVersionTooOld { found: i32, supported: i32 },

    #[error("Backup failed at {path}: {reason}")]
    BackupFailed { path: String, reason: String },

    #[error("Resource locked: {resource}")]
    LockUnavailable { resource: String },

    // IPC
    #[error("unknown IPC method: {method}")]
    UnknownMethod { method: String },

    /// An error the peer reported — the engine answering a CLI call, or a
    /// server rejecting a handshake.
    ///
    /// `detail` keeps the peer's *structured* error (spec §5.2 — the
    /// `--json` consumer needs it, a flat message is not enough). It is
    /// boxed because `AppError` would otherwise contain itself: a direct
    /// `Option<AppError>` field is E0072, "recursive type has infinite
    /// size". `Box` is transparent for serde — the wire shape is
    /// `{"type":…,"data":{…}}` either way.
    ///
    /// `kind` has two vocabularies, depending on where the error came from:
    ///
    /// - A **method failure** — `kind` is the peer's `AppError` variant name
    ///   (e.g. `"ProfileNotFound"`).
    /// - A **handshake rejection** — `kind` is a synthetic category:
    ///   `"HelloRejected"`, `"InvalidToken"` or `"ProtocolMismatch"`.
    ///   These three are string literals in `ipc/client.rs`.
    #[error("remote error: {message}")]
    Remote {
        kind: String,
        message: String,
        detail: Option<Box<AppError>>,
    },

    /// The engine is running, but this build cannot reach it.
    ///
    /// "Cannot reach the engine" is **not** "there is no engine": the
    /// engine wrote its endpoint file, so it is there — this build simply
    /// cannot talk to it (no transport on this platform, or a transport it
    /// does not speak).
    ///
    /// The CLI must not write the profile files in that case: the engine
    /// holds its own copy in memory, and two writers mean a silent fork
    /// (spec §4.2).
    #[error("the engine is running but cannot be reached: {reason}")]
    EngineUnreachable { reason: String },

    /// Nothing is listening on the engine's socket any more.
    ///
    /// The connection was **refused**, or the socket path does not exist:
    /// the engine is gone. This is the *only* IPC failure that lets the
    /// CLI delete the engine's registration file — every other failure
    /// (a broken handshake, a socket we may not open) may describe an
    /// engine that is still running.
    ///
    /// The mirror image of [`AppError::EngineUnreachable`]: "not listening"
    /// means the engine is gone, "cannot be reached" means it may well be
    /// alive.
    #[error("the engine is not listening on {path}: {reason}")]
    EngineNotListening { path: String, reason: String },

    /// The headless daemon could not be started.
    ///
    /// The CLI starts a daemon when a tunnel command needs an engine and
    /// nobody owns one (spec §4.3). This says why that did not work out.
    #[error("failed to start engine daemon ({reason})")]
    EngineSpawnFailed { reason: String },

    /// The running engine is the **GUI**, not the daemon.
    ///
    /// The CLI refuses to stop it: the GUI owns the engine the user is
    /// working in, and stopping it would take their tunnels down with it
    /// (spec §4.2).
    ///
    /// Its own variant, not an I/O error: nothing failed to be read or
    /// written, and a made-up path in the message would send the user
    /// looking for a file that does not exist.
    #[error("the running engine is the GUI, not a daemon — refusing to stop it")]
    EngineIsGui,

    /// The engine did not go away after it was asked to shut down.
    ///
    /// The request was delivered and the engine did not leave. Its own
    /// variant — no file was read or written, so an I/O error would
    /// invent a failure that did not happen.
    #[error("the engine did not shut down")]
    EngineShutdownFailed,

    // Validation
    #[error("Validation failed: {issues:?}")]
    Validation { issues: Vec<String> },
}

impl AppError {
    /// Convert to a flat string for IPC transport.
    pub fn to_flat_string(&self) -> String {
        self.to_string()
    }

    /// The error's discriminator — the `AppError` variant name, e.g.
    /// `"ProfileNotFound"`.
    ///
    /// This is what a `--json` consumer branches on (spec §6.6). It comes
    /// straight off `AppError`'s own serde tag — `{"type": "<Variant>", …}` —
    /// so there is no hand-maintained variant-name table to drift. (The IPC
    /// layer's [`crate::ipc::WireError`] derives its `kind` the same way.)
    ///
    /// [`AppError::Remote`] is the one exception: its `kind` is the *peer's*
    /// discriminator (already resolved by the IPC client), which is what the
    /// caller wants to branch on.
    pub fn kind(&self) -> String {
        match self {
            AppError::Remote { kind, .. } => kind.clone(),
            other => serde_json::to_value(other)
                .ok()
                .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_string))
                .unwrap_or_else(|| "Unknown".to_string()),
        }
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Io {
            path: "<io>".to_string(),
            reason: e.to_string(),
        }
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        AppError::Decode {
            path: "<json>".to_string(),
            reason: e.to_string(),
        }
    }
}

impl From<tokio::task::JoinError> for AppError {
    fn from(e: tokio::task::JoinError) -> Self {
        AppError::Io {
            path: "<task>".to_string(),
            reason: e.to_string(),
        }
    }
}
