//! The client side of the local IPC.
//!
//! Connects to the engine socket, completes the handshake and invokes
//! methods. One request at a time — the CLI is a short-lived process that
//! asks a question and prints the answer.

use crate::error::AppError;
use crate::ipc::{ClientFrame, EngineInfo, ServerFrame, WireError, PROTOCOL_VERSION};
use serde_json::Value;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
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
                // version it does not speak.
                return Err(AppError::Remote {
                    kind: "HelloRejected".into(),
                    message: format!("handshake rejected: {reason}"),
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
                    return Err(AppError::Remote {
                        kind: wire.kind,
                        message: wire.message,
                    });
                }
                // Skip frames for other ids and handshake leftovers.
                _ => continue,
            }
        }
    }
}

fn io_err(e: std::io::Error) -> AppError {
    AppError::Io {
        path: "<ipc>".into(),
        reason: e.to_string(),
    }
}

async fn write_frame<W>(writer: &mut W, frame: &ClientFrame) -> Result<(), AppError>
where
    W: AsyncWrite + Unpin,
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
