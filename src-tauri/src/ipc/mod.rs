//! Local engine IPC.
//!
//! Transport: a Unix domain socket on macOS/Linux, a 127.0.0.1 ephemeral port
//! on Windows. Both carry newline-delimited JSON frames.
//!
//! The endpoint file (`<data_dir>/run/engine.json`) tells the CLI where to
//! connect and carries the auth token.

pub mod endpoint;
pub mod lock;

use crate::error::AppError;
use serde::{Deserialize, Serialize};

/// Wire protocol version. Bump on incompatible frame changes.
pub const PROTOCOL_VERSION: u32 = 1;

/// A frame sent by the client.
///
/// The `type` tag is **lowercase on the wire** (spec §5.2):
/// `{"type":"hello",…}` / `{"type":"call",…}`. The Rust variants stay
/// PascalCase — `rename_all` only changes the serialized representation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    /// First frame of a connection — must carry the endpoint token.
    Hello { token: String },
    /// A method invocation.
    Call {
        id: u64,
        method: String,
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

/// Structured error: a flat message for humans plus the original `AppError`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireError {
    pub kind: String,
    pub message: String,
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
