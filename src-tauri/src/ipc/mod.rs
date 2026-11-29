//! Local engine IPC.
//!
//! Transport: a Unix domain socket. The Windows TCP fallback described in the
//! design spec is **not implemented** — `client` and `server` are
//! `#[cfg(unix)]`, so on Windows the engine has no IPC transport yet.
//!
//! Frames are newline-delimited JSON. The endpoint file
//! (`<data_dir>/run/engine.json`) tells the CLI where to connect and carries
//! the auth token.

// The socket transport is a Unix domain socket. The spec (§5.1) describes a
// 127.0.0.1 port for Windows — that transport does not exist yet, so the
// socket layer is Unix-only for now. The frame types and the method
// vocabulary below are transport-independent and always available.
#[cfg(unix)]
pub mod client;
pub mod endpoint;
pub mod lock;
#[cfg(unix)]
pub mod server;

use crate::error::AppError;
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use tokio::io::{AsyncWrite, AsyncWriteExt};

/// Wire protocol version. Bump on incompatible frame changes.
pub const PROTOCOL_VERSION: u32 = 1;

/// Socket file name inside the run directory (spec §5.1).
pub const SOCKET_FILE: &str = "engine.sock";

/// Process roles (spec §4.1).
pub mod role {
    /// The Tauri GUI process.
    pub const GUI: &str = "gui";
    /// The headless daemon process.
    pub const DAEMON: &str = "daemon";
}

/// The words a `hello_rejected` reason carries.
///
/// The client turns them into a `kind` so a caller never has to match on the
/// message text. They are part of the wire contract — the server writes them,
/// the client reads them, so they live here instead of being spelled out on
/// both sides.
///
/// Crate-internal: only `ipc::client` and `ipc::server` speak this
/// vocabulary, and callers see the synthetic `kind` instead.
pub(crate) mod rejection {
    /// The peer presented the wrong auth token.
    pub const INVALID_TOKEN: &str = "invalid token";
    /// The peer speaks a different protocol version.
    pub const PROTOCOL_MISMATCH: &str = "protocol mismatch";
}

/// Method names — the wire vocabulary (spec §5.3).
///
/// One place per name so a typo becomes a compile error instead of a
/// runtime "unknown IPC method".
pub mod method {
    pub const LIST_PROFILES: &str = "list_profiles";
    pub const CREATE_PROFILE: &str = "create_profile";
    pub const UPDATE_PROFILE: &str = "update_profile";
    pub const DELETE_PROFILE: &str = "delete_profile";
    pub const DUPLICATE_PROFILE: &str = "duplicate_profile";
    pub const LIST_TUNNELS: &str = "list_tunnels";
    pub const START_TUNNEL: &str = "start_tunnel";
    pub const STOP_TUNNEL: &str = "stop_tunnel";
    pub const STOP_ALL_TUNNELS: &str = "stop_all_tunnels";
    pub const LIST_SSH_HOSTS: &str = "list_ssh_hosts";
    pub const RESOLVE_SSH_HOST: &str = "resolve_ssh_host";
    pub const TEST_SSH_CONNECTION: &str = "test_ssh_connection";
    pub const GET_SETTINGS: &str = "get_settings";
    pub const UPDATE_SETTINGS: &str = "update_settings";
    pub const ENGINE_INFO: &str = "engine_info";
    pub const ENGINE_SHUTDOWN: &str = "engine_shutdown";
}

/// A frame sent by the client.
///
/// The `type` tag is **lowercase on the wire** (spec §5.2):
/// `{"type":"hello",…}` / `{"type":"call",…}`. The Rust variants stay
/// PascalCase — `rename_all` only changes the serialized representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    /// First frame of a connection — must carry the endpoint token and the
    /// protocol version the client speaks.
    ///
    /// `protocol` defaults to 0 when it is missing: a client that does not
    /// say which version it speaks speaks an unknown one, and the server
    /// answers with a clean `hello_rejected` instead of a decode error.
    Hello {
        token: String,
        #[serde(default)]
        protocol: u32,
    },
    /// A method invocation.
    Call {
        id: u64,
        method: String,
        /// Always present — a method with no arguments sends `{}`, never
        /// `null` and never an omitted field.
        params: serde_json::Value,
    },
}

/// A frame sent by the server.
///
/// The `type` tag is lowercase on the wire (spec §5.2):
/// `{"type":"hello_ok",…}` / `{"type":"result",…}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    HelloOk {
        engine: EngineInfo,
    },
    HelloRejected {
        reason: String,
    },
    Result {
        id: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<WireError>,
    },
}

/// Metadata about the running engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineInfo {
    pub pid: u32,
    /// `"gui"` or `"daemon"`.
    pub role: String,
    pub version: String,
    pub protocol: u32,
    pub started_at: chrono::DateTime<chrono::Utc>,
}

/// The response of the `engine_info` method (spec §5.3).
///
/// Distinct from [`EngineInfo`], which is the hello-handshake payload:
/// the handshake carries the protocol version and the start timestamp, this
/// one carries the live uptime and the number of tunnels that are not
/// stopped.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineInfoResponse {
    pub pid: u32,
    pub role: String,
    pub version: String,
    pub uptime_ms: u64,
    pub tunnel_count: usize,
}

/// Structured error: a flat message for humans plus the original `AppError`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireError {
    /// The `AppError` variant name — PascalCase, straight off `AppError`'s
    /// own serde tag. Not affected by the frame's lowercase `type` tag.
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<AppError>,
}

impl WireError {
    pub fn from_app_error(err: &AppError) -> Self {
        // `AppError` serializes as `{"type": "<Variant>", "data": {…}}` — reuse
        // the tag instead of hand-maintaining a variant-name table.
        let kind = serde_json::to_value(err)
            .ok()
            .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_string))
            .unwrap_or_else(|| "Unknown".to_string());
        Self {
            kind,
            message: err.to_string(),
            detail: Some(err.clone()),
        }
    }
}

// --- frame transport ---

/// Encode one frame and write it as a single NDJSON line.
///
/// Both ends of the protocol write frames — the encoding *is* the contract
/// between the two processes, so there is exactly one implementation of it.
/// Two copies would let one side drift (a changed newline, a missing
/// flush) and the failure would only show up at runtime, on the wire.
#[cfg(unix)]
pub async fn write_frame<W, F>(writer: &mut W, frame: &F) -> Result<(), AppError>
where
    W: AsyncWrite + Unpin,
    F: Serialize,
{
    let mut text = serde_json::to_string(frame).map_err(|e| AppError::Encode {
        path: "<ipc>".into(),
        reason: e.to_string(),
    })?;
    text.push('\n');
    writer.write_all(text.as_bytes()).await.map_err(io_err)?;
    writer.flush().await.map_err(io_err)?;
    Ok(())
}

/// Map a socket I/O error into the app's single error type.
#[cfg(unix)]
pub fn io_err(e: std::io::Error) -> AppError {
    AppError::Io {
        path: "<ipc>".into(),
        reason: e.to_string(),
    }
}
