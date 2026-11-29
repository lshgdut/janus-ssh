//! The client side of the local IPC.
//!
//! Connects to the engine socket, completes the handshake and invokes
//! methods. One request at a time — the CLI is a short-lived process that
//! asks a question and prints the answer.

use crate::error::AppError;
use crate::ipc::rejection;
use crate::ipc::{
    io_err, write_frame, ClientFrame, EngineInfo, ServerFrame, WireError, PROTOCOL_VERSION,
};
use serde_json::Value;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixStream;

/// A connected engine.
#[derive(Debug)]
pub struct IpcClient {
    reader: BufReader<tokio::io::ReadHalf<UnixStream>>,
    writer: tokio::io::WriteHalf<UnixStream>,
    info: EngineInfo,
    next_id: u64,
}

impl IpcClient {
    /// Connect and complete the handshake.
    pub async fn connect_unix(path: &Path, token: &str) -> Result<IpcClient, AppError> {
        let stream = UnixStream::connect(path).await.map_err(|e| AppError::Io {
            path: path.display().to_string(),
            reason: e.to_string(),
        })?;
        let (reader, mut writer) = tokio::io::split(stream);
        let mut reader = BufReader::new(reader);

        write_frame(
            &mut writer,
            &ClientFrame::Hello {
                token: token.to_string(),
                protocol: PROTOCOL_VERSION,
            },
        )
        .await?;

        let mut line = String::new();
        if reader.read_line(&mut line).await.map_err(io_err)? == 0 {
            return Err(AppError::Io {
                path: "<ipc>".into(),
                reason: "the engine closed the connection during the handshake".into(),
            });
        }
        let frame: ServerFrame = serde_json::from_str(line.trim()).map_err(|e| AppError::Decode {
            path: "<ipc>".into(),
            reason: e.to_string(),
        })?;

        let info = match frame {
            ServerFrame::HelloOk { engine } => engine,
            ServerFrame::HelloRejected { reason } => {
                // The engine turned us away — a wrong token or a protocol
                // version it does not speak. The distinction belongs in
                // `kind`: a caller must not have to match on the message
                // text to tell "your token is wrong" from "your protocol
                // version is wrong".
                let kind = if reason.contains(rejection::INVALID_TOKEN) {
                    "InvalidToken"
                } else if reason.contains(rejection::PROTOCOL_MISMATCH) {
                    "ProtocolMismatch"
                } else {
                    "HelloRejected"
                };
                return Err(AppError::Remote {
                    kind: kind.to_string(),
                    message: format!("handshake rejected: {reason}"),
                    // A rejection carries no structured error — there is no
                    // method call behind it that could have failed.
                    detail: None,
                });
            }
            other => {
                return Err(AppError::Decode {
                    path: "<ipc>".into(),
                    reason: format!("unexpected frame: {other:?}"),
                })
            }
        };

        Ok(IpcClient {
            reader,
            writer,
            info,
            next_id: 1,
        })
    }

    /// The engine's handshake metadata.
    pub fn info(&self) -> &EngineInfo {
        &self.info
    }

    /// Invoke a method and wait for its result.
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, AppError> {
        let id = self.next_id;
        self.next_id += 1;

        write_frame(
            &mut self.writer,
            &ClientFrame::Call {
                id,
                method: method.to_string(),
                params,
            },
        )
        .await?;

        let mut line = String::new();
        loop {
            line.clear();
            let n = self.reader.read_line(&mut line).await.map_err(io_err)?;
            if n == 0 {
                return Err(AppError::Io {
                    path: "<ipc>".into(),
                    reason: "engine disconnected".into(),
                });
            }
            let frame: ServerFrame = serde_json::from_str(line.trim()).map_err(|e| {
                AppError::Decode {
                    path: "<ipc>".into(),
                    reason: e.to_string(),
                }
            })?;

            match frame {
                ServerFrame::Result {
                    id: rid,
                    ok,
                    value,
                    error,
                } if rid == id => {
                    if ok {
                        return Ok(value.unwrap_or(Value::Null));
                    }
                    let wire = error.unwrap_or_else(|| WireError {
                        kind: "Unknown".into(),
                        message: "unknown error".into(),
                        detail: None,
                    });
                    // The structured error is kept, not thrown away: spec §5.2
                    // sends `detail` for the `--json` consumer, and a flat
                    // message alone cannot be re-serialized by the CLI.
                    return Err(AppError::Remote {
                        kind: wire.kind,
                        message: wire.message,
                        detail: wire.detail.map(Box::new),
                    });
                }
                // Skip frames for other ids and handshake leftovers.
                _ => continue,
            }
        }
    }
}
