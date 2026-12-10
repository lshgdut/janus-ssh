use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A project — a named group of profiles that belong together.
///
/// The membership lives on the profile (`Profile::project_id`), not here:
/// a project is a label plus a place in the list, and deleting one only
/// unbinds its profiles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    /// Unique across every project.
    pub name: String,
    /// One of [`PROJECT_COLORS`] — a token, not a hex value.
    pub color: String,
    pub description: Option<String>,
    /// The project's place in the list; written only by `create` and `reorder`.
    pub order: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The colours a project may take.
///
/// Rust and the frontend share this vocabulary: the frontend maps a token
/// to a CSS class, and the service rejects anything else.
pub const PROJECT_COLORS: [&str; 8] = [
    "slate", "blue", "green", "amber", "rose", "violet", "cyan", "orange",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: Uuid,
    pub name: String,
    pub ssh_host_alias: String,
    pub forwards: Vec<PortForward>,
    pub behavior: Behavior,
    /// The project this profile belongs to — `None` means "ungrouped".
    ///
    /// `#[serde(default)]` so a V1 `profiles.json` (which has no such key)
    /// still loads.
    #[serde(default)]
    pub project_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortForward {
    pub id: Uuid,
    pub local_host: String,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
    pub label: Option<String>,
}

impl PortForward {
    pub fn ssh_argument(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.local_host, self.local_port, self.remote_host, self.remote_port
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Behavior {
    pub enabled: bool,
    pub auto_reconnect: bool,
    pub auto_start: bool,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_reconnect: true,
            auto_start: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum TunnelState {
    Stopped,
    Starting,
    Running,
    Reconnecting,
    Stopping,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum TerminationReason {
    UserRequested,
    ProcessExited,
    ApplicationShutdown,
    StartupFailure,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tunnel {
    pub profile_id: Uuid,
    pub state: TunnelState,
    pub pid: Option<i32>,
    pub started_at: Option<DateTime<Utc>>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

impl Tunnel {
    pub fn mark_stopping(&mut self) {
        self.state = TunnelState::Stopping;
    }

    pub fn mark_stopped(&mut self, now: DateTime<Utc>) {
        self.state = TunnelState::Stopped;
        self.stopped_at = Some(now);
        self.pid = None;
        self.last_error = None;
    }

    /// The tunnel failed: the ssh process died on its own, or it could not
    /// be stopped in time.
    ///
    /// **The one place that writes the failed state** — the same rule as
    /// [`Tunnel::mark_stopped`]: a caller that hand-writes the fields is a
    /// caller that will eventually write them wrong (the reason the
    /// natural-death path used to duplicate `mark_stopped` field by field
    /// is exactly the kind of copy that goes stale).
    ///
    /// **The pid is cleared even when the process may still be alive.**
    /// The stop-timeout path is the case that matters: the ssh process
    /// did not go away, and the tunnel says "failed" — but the engine can
    /// still kill it, because the process manager keeps track of the pid
    /// it spawned. The tunnel's `pid` is the tunnel's *own* view of the
    /// world ("this tunnel has no process of its own any more"); a
    /// process that outlived its tunnel is the manager's business.
    pub fn mark_failed(&mut self, now: DateTime<Utc>, error: impl Into<String>) {
        self.state = TunnelState::Error;
        self.stopped_at = Some(now);
        self.pid = None;
        self.last_error = Some(error.into());
    }

    /// The tunnel is down, and it is coming back.
    ///
    /// This is the state a tunnel is in **while it waits for its next
    /// attempt**. It is not `Error`: an error is the end of the road,
    /// and this is not — the retry is on its way.
    ///
    /// It matters beyond the wording: the daemon's idle watchdog counts
    /// a `Reconnecting` tunnel as *alive* (so does the CLI's "is it
    /// running?" check). A tunnel that says `Error` while its retry is
    /// waiting looks idle to the watchdog — and the daemon walks away
    /// from it, taking the pending retry with it.
    ///
    /// `error` is the reason the tunnel went down. It is **kept**, not
    /// cleared: the user has to see why the tunnel is not up, and the
    /// attempt that is on its way has not fixed that yet. It is `None`
    /// when the tunnel ended without a fault (a clean exit).
    ///
    /// **What `stopped_at` means here.** It is the moment the tunnel
    /// **went down** — not the moment somebody stopped it. A tunnel that
    /// is waiting for its retry was not stopped by anybody; it fell
    /// over, and this is when it fell. The field keeps the same meaning
    /// it has in [`Tunnel::mark_failed`] ("the tunnel is not up since"),
    /// so the frontend does not have to tell the two states apart.
    ///
    /// `started_at` is **not** touched: it still holds the moment the
    /// *last attempt* came up. It is overwritten when the next attempt
    /// succeeds.
    pub fn mark_reconnecting(&mut self, now: DateTime<Utc>, error: Option<String>) {
        self.state = TunnelState::Reconnecting;
        self.pid = None;
        self.stopped_at = Some(now);
        self.last_error = error;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshHost {
    pub alias: String,
    pub user: Option<String>,
    pub hostname: Option<String>,
    pub port: Option<u16>,
    pub identity_files: Vec<String>,
    pub proxy_jump: Option<String>,
    pub forward_agent: Option<bool>,
    pub server_alive_interval: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedHostConfig {
    pub alias: String,
    pub user: Option<String>,
    pub hostname: Option<String>,
    pub port: Option<u16>,
    pub identity_files: Vec<String>,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ConnectionTestResult {
    Reachable { latency_ms: u32 },
    Unreachable { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedPID {
    pub pid: i32,
    pub exe_path: String,
    pub profile_id: Uuid,
    pub started_at: DateTime<Utc>,
}

/// One profile whose start/stop did not work, and why.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunFailure {
    pub name: String,
    pub error: String,
}

/// What a batch start/stop did.
///
/// `changed` — the profiles that were actually started (or stopped).
/// `skipped` — the ones that were already in the target state, disabled, or
/// nothing to do. `failed` — the ones that refused, with the reason.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunReport {
    pub changed: Vec<String>,
    pub skipped: Vec<String>,
    pub failed: Vec<RunFailure>,
}
