//! The client side of the local IPC.
//!
//! Connects to the engine socket, completes the handshake and invokes
//! methods. One request at a time — the CLI is a short-lived process that
//! asks a question and prints the answer.

use crate::error::AppError;
use crate::ipc::rejection;
use crate::ipc::{
    read_frame_line, write_frame, ClientFrame, EngineInfo, ServerFrame, WireError, PROTOCOL_VERSION,
};
use serde_json::Value;
use std::path::Path;
use tokio::io::BufReader;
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
    /// Connect and complete the handshake, speaking the current protocol
    /// version.
    pub async fn connect_unix(path: &Path, token: &str) -> Result<IpcClient, AppError> {
        Self::connect_unix_with_protocol(path, token, PROTOCOL_VERSION).await
    }

    /// Connect and complete the handshake, speaking a *given* protocol
    /// version.
    ///
    /// The version is a parameter so a peer speaking a different one can be
    /// reached on purpose — the "protocol mismatch" rejection is part of the
    /// contract, so it has to be reachable from a test.
    ///
    /// **Where the failure happened matters.** The caller has to be able to
    /// tell "nothing is listening on that socket" (the engine is gone) from
    /// "the connection came up but the handshake broke" (the peer may still
    /// be running). Only the first one may delete the engine's registration
    /// file. See [`connect_error`].
    pub async fn connect_unix_with_protocol(
        path: &Path,
        token: &str,
        protocol: u32,
    ) -> Result<IpcClient, AppError> {
        let stream = UnixStream::connect(path)
            .await
            .map_err(|e| connect_error(path, &e))?;
        let (reader, mut writer) = tokio::io::split(stream);
        let mut reader = BufReader::new(reader);

        // Everything below this line is the **handshake** stage: the
        // connection is up, the peer accepted us. A failure here is an
        // `AppError::Io` (or a decode error) — it says nothing about the
        // peer's liveness, so it must never be read as "the engine is
        // gone".
        write_frame(
            &mut writer,
            &ClientFrame::Hello {
                token: token.to_string(),
                protocol,
            },
        )
        .await?;

        // **The line is read with a ceiling.** The peer is whoever is
        // listening on the socket — and the handshake is the first thing
        // that is read, before the token is checked.
        let Some(line) = read_frame_line(&mut reader).await? else {
            return Err(AppError::Io {
                path: "<ipc>".into(),
                reason: "the engine closed the connection during the handshake".into(),
            });
        };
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
                return Err(AppError::Remote {
                    kind: rejection_kind(&reason).to_string(),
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

        loop {
            let Some(line) = read_frame_line(&mut self.reader).await? else {
                return Err(AppError::Io {
                    path: "<ipc>".into(),
                    reason: "engine disconnected".into(),
                });
            };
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

/// Map a failed `connect` into the app's single error type.
///
/// The distinction is the whole point of this function:
///
/// - **Nothing is listening** — the connection was refused, or the socket
///   path does not exist. The engine is gone; its registration file is
///   stale. → [`AppError::EngineNotListening`].
/// - **We could not even try** — the process ran out of file descriptors
///   (`EMFILE`/`ENFILE`), the socket's permissions or owner changed
///   (`EACCES`), the listener's backlog is full (`EAGAIN`), and so on.
///   The engine may well be alive; we are the ones who are stuck. →
///   [`AppError::EngineUnreachable`].
///
/// A plain [`AppError::Io`] would blur those two together, and the CLI
/// would then delete the registration of a *live* engine and write the
/// profile files behind its back — two writers, a silent fork (spec §4.2).
fn connect_error(path: &Path, e: &std::io::Error) -> AppError {
    match e.kind() {
        // ECONNREFUSED — the socket file is there, nobody accepts on it.
        // ENOENT — the socket file is gone; the engine removed it on its
        // way out.
        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound => {
            AppError::EngineNotListening {
                path: path.display().to_string(),
                reason: e.to_string(),
            }
        }
        // Everything else never reached the peer.
        _ => AppError::EngineUnreachable {
            reason: format!("cannot connect to the engine at {}: {e}", path.display()),
        },
    }
}

/// Map a handshake rejection reason to the `kind` a caller matches on.
///
/// The whole point of the mapping is that a caller never has to look at the
/// message text: "your token is wrong" and "your protocol version is
/// wrong" are different failures and must not look alike.
///
/// The three values are the vocabulary documented on
/// [`crate::error::AppError::Remote`].
fn rejection_kind(reason: &str) -> &'static str {
    if reason.contains(rejection::INVALID_TOKEN) {
        "InvalidToken"
    } else if reason.contains(rejection::PROTOCOL_MISMATCH) {
        "ProtocolMismatch"
    } else {
        "HelloRejected"
    }
}

#[cfg(test)]
mod tests {
    use super::{connect_error, rejection_kind};
    use crate::error::AppError;
    use std::path::Path;

    /// An I/O error with a given kind — the classification only looks at
    /// the kind, so the message does not matter.
    fn io_error(kind: std::io::ErrorKind) -> std::io::Error {
        std::io::Error::new(kind, "boom")
    }

    #[test]
    fn a_refused_connection_means_nothing_is_listening() {
        // ECONNREFUSED — the engine is gone, its registration is stale.
        let err = connect_error(
            Path::new("/run/engine.sock"),
            &io_error(std::io::ErrorKind::ConnectionRefused),
        );
        match err {
            AppError::EngineNotListening { path, .. } => {
                assert_eq!(path, "/run/engine.sock");
            }
            other => panic!("expected EngineNotListening, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_socket_means_nothing_is_listening() {
        // ENOENT — the engine removed its socket on the way out.
        let err = connect_error(
            Path::new("/run/engine.sock"),
            &io_error(std::io::ErrorKind::NotFound),
        );
        assert!(
            matches!(err, AppError::EngineNotListening { .. }),
            "got {err:?}"
        );
    }

    #[test]
    fn a_connect_failure_that_never_reached_the_peer_is_not_a_dead_engine() {
        // These are the dangerous ones: the engine is *alive*, we just
        // could not reach it. Treating them as "the engine is gone" would
        // delete a live engine's registration and fork the profile files.
        for kind in [
            std::io::ErrorKind::PermissionDenied, // EACCES
            std::io::ErrorKind::WouldBlock,       // EAGAIN — backlog full
            std::io::ErrorKind::Other,            // EMFILE / ENFILE / …
        ] {
            let err = connect_error(Path::new("/run/engine.sock"), &io_error(kind));
            assert!(
                matches!(err, AppError::EngineUnreachable { .. }),
                "{kind:?} must not look like a dead engine: {err:?}"
            );
        }
    }

    #[test]
    fn a_wrong_token_is_its_own_kind() {
        assert_eq!(rejection_kind("invalid token"), "InvalidToken");
    }

    #[test]
    fn a_protocol_mismatch_is_its_own_kind() {
        assert_eq!(
            rejection_kind("protocol mismatch: server 1, client 2"),
            "ProtocolMismatch"
        );
    }

    #[test]
    fn an_unclassified_rejection_falls_back_to_the_generic_kind() {
        // The server also rejects a first frame that is not a hello —
        // that reason names neither of the two known causes.
        assert_eq!(rejection_kind("expected hello"), "HelloRejected");
    }
}
