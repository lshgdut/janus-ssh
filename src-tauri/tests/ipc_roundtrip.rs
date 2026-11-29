#![cfg(unix)]
//! IPC 端到端：真 server + 真 client 走完一轮。
//!
//! 这里跑的是真正的 Unix socket —— 不是 mock。握手、方法分派、错误回传
//! 都是线格式，任何一端改了形状这个文件就会红。
//!
//! 整个文件是 `#[cfg(unix)]`：`ipc::client` / `ipc::server` 只在 Unix 上存在
//! （Windows 的 TCP 传输还没实现），不加这个属性，`cargo test` 在 Windows 上
//! 会直接编译失败（unresolved import）。

use janus_ssh_lib::error::AppError;
use janus_ssh_lib::ipc::client::IpcClient;
use janus_ssh_lib::ipc::method;
use janus_ssh_lib::ipc::server::{bind_unix, generate_token, serve, ServerContext};
use janus_ssh_lib::ipc::ServerFrame;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::watch;
use std::time::Duration;

const TEST_TOKEN: &str = "test-token";

/// A running server plus a client that already completed the handshake.
struct TestServer {
    /// The shutdown sender — dropping it stops the accept loop, so the
    /// server has to keep it alive for as long as the test runs.
    _shutdown: watch::Sender<bool>,
    socket: PathBuf,
    client: IpcClient,
    /// The directory the socket lives in — dropping it deletes the socket.
    _socket_dir: TempDir,
    /// The engine's data directory — the engine owns it.
    _data_dir: TempDir,
}

/// Start a server with the given role and connect a client to it.
async fn start_server_with_role(role: &str) -> TestServer {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = tempfile::tempdir().unwrap();
    let svc = janus_ssh_lib::engine::bootstrap(data_dir.path()).await.unwrap();

    let socket = dir.path().join("engine.sock");
    let listener = bind_unix(&socket).unwrap();

    let ctx = Arc::new(ServerContext {
        engine: Arc::new(svc),
        role: role.into(),
        started_at: chrono::Utc::now(),
        token: TEST_TOKEN.into(),
        on_mutated: None,
    });

    let (shutdown, rx) = watch::channel(false);
    tokio::spawn(async move {
        serve(listener, ctx, rx).await;
    });

    // 等待 socket 出现
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let client = IpcClient::connect_unix(&socket, TEST_TOKEN).await.unwrap();
    TestServer {
        _shutdown: shutdown,
        socket,
        client,
        _socket_dir: dir,
        _data_dir: data_dir,
    }
}

/// Start a daemon-role server.
async fn start_server() -> TestServer {
    start_server_with_role("daemon").await
}

#[tokio::test]
async fn hello_returns_engine_info() {
    let server = start_server().await;
    let info = server.client.info().clone();
    assert_eq!(info.role, "daemon");
    assert_eq!(info.protocol, janus_ssh_lib::ipc::PROTOCOL_VERSION);
    assert_eq!(info.pid, std::process::id());
    assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn wrong_token_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = tempfile::tempdir().unwrap();
    let svc = janus_ssh_lib::engine::bootstrap(data_dir.path()).await.unwrap();
    let sock_path = dir.path().join("engine.sock");
    let listener = bind_unix(&sock_path).unwrap();
    let ctx = Arc::new(ServerContext {
        engine: Arc::new(svc),
        role: "daemon".into(),
        started_at: chrono::Utc::now(),
        token: "right-token".into(),
        on_mutated: None,
    });
    let (_tx, rx) = watch::channel(false);
    tokio::spawn(async move { serve(listener, ctx, rx).await; });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let err = IpcClient::connect_unix(&sock_path, "wrong-token")
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("rejected"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn a_client_speaking_another_protocol_version_is_rejected() {
    let server = start_server().await;

    // A raw client — `IpcClient` always sends the current protocol version,
    // so the mismatch has to be hand-made.
    let stream = tokio::net::UnixStream::connect(&server.socket).await.unwrap();
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = tokio::io::BufReader::new(reader);
    let hello = json!({
        "type": "hello",
        "token": TEST_TOKEN,
        "protocol": janus_ssh_lib::ipc::PROTOCOL_VERSION + 1,
    });
    writer
        .write_all(format!("{hello}\n").as_bytes())
        .await
        .unwrap();

    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let frame: ServerFrame = serde_json::from_str(line.trim()).unwrap();
    match frame {
        ServerFrame::HelloRejected { reason } => {
            assert!(
                reason.contains("protocol"),
                "the rejection must name the protocol, got: {reason}"
            );
        }
        other => panic!("expected a rejection, got {other:?}"),
    }
}

#[tokio::test]
async fn a_client_that_does_not_name_a_protocol_is_rejected() {
    let server = start_server().await;

    // An old client — no protocol field at all.
    let stream = tokio::net::UnixStream::connect(&server.socket).await.unwrap();
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = tokio::io::BufReader::new(reader);
    writer
        .write_all(b"{\"type\":\"hello\",\"token\":\"test-token\"}\n")
        .await
        .unwrap();

    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let frame: ServerFrame = serde_json::from_str(line.trim()).unwrap();
    match frame {
        ServerFrame::HelloRejected { reason } => {
            assert!(
                reason.contains("protocol"),
                "the rejection must name the protocol, got: {reason}"
            );
        }
        other => panic!("expected a rejection, got {other:?}"),
    }
}

#[tokio::test]
async fn create_and_list_profiles_over_ipc() {
    let mut server = start_server().await;

    let created = server
        .client
        .call(
            method::CREATE_PROFILE,
            json!({
                "name": "alpha",
                "ssh_host_alias": "example",
                "forwards": [],
                "behavior": { "enabled": true, "auto_reconnect": true, "auto_start": false },
            }),
        )
        .await
        .unwrap();

    assert_eq!(created["name"], "alpha");

    let listed = server
        .client
        .call(method::LIST_PROFILES, json!({}))
        .await
        .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn unknown_method_returns_an_error() {
    let mut server = start_server().await;
    let err = server
        .client
        .call("no_such_method", json!({}))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("unknown IPC method"),
        "got: {err}"
    );
}

#[tokio::test]
async fn every_method_constant_has_a_dispatch_branch() {
    // 少一个分派分支不会编译失败 —— 它只在运行时变成 "unknown IPC method"。
    // 所以这里把 16 个方法常量全跑一遍，断言没有一个走不通。
    //
    // 用 GUI 角色：`engine_shutdown` 只有 daemon 角色能调，用 GUI 角色时它
    // 报角色错误而不是把服务器关掉 —— 后面的方法才有机会跑到。
    let mut server = start_server_with_role("gui").await;

    let methods = [
        method::LIST_PROFILES,
        method::CREATE_PROFILE,
        method::UPDATE_PROFILE,
        method::DELETE_PROFILE,
        method::DUPLICATE_PROFILE,
        method::LIST_TUNNELS,
        method::START_TUNNEL,
        method::STOP_TUNNEL,
        method::STOP_ALL_TUNNELS,
        method::LIST_SSH_HOSTS,
        method::RESOLVE_SSH_HOST,
        method::TEST_SSH_CONNECTION,
        method::GET_SETTINGS,
        method::UPDATE_SETTINGS,
        method::ENGINE_INFO,
        method::ENGINE_SHUTDOWN,
    ];

    for m in methods {
        // 参数是空的：有的方法会因此报参数错误，有的会正常返回 —— 都不要紧。
        // 唯一要排除的是 "unknown method"，它说明这个常量没有分派分支。
        if let Err(err) = server.client.call(m, json!({})).await {
            let unknown = match &err {
                AppError::Remote { kind, detail, .. } => {
                    kind == "UnknownMethod"
                        || matches!(detail.as_deref(), Some(AppError::UnknownMethod { .. }))
                }
                _ => false,
            };
            assert!(!unknown, "method `{m}` has no dispatch branch: {err:?}");
        }
    }
}

#[tokio::test]
async fn profile_not_found_is_reported_with_its_message() {
    let mut server = start_server().await;
    let missing = uuid::Uuid::new_v4().to_string();
    let err = server
        .client
        .call(method::DELETE_PROFILE, json!({ "id": missing }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("profile not found"), "got: {err}");
}

#[tokio::test]
async fn settings_round_trip_over_ipc() {
    let mut server = start_server().await;

    let mut settings = server
        .client
        .call(method::GET_SETTINGS, json!({}))
        .await
        .unwrap();
    assert_eq!(settings["general"]["theme"], "System");

    settings["general"]["show_menu_bar_icon"] = Value::Bool(false);
    server
        .client
        .call(method::UPDATE_SETTINGS, json!({ "settings": settings }))
        .await
        .unwrap();

    let after = server
        .client
        .call(method::GET_SETTINGS, json!({}))
        .await
        .unwrap();
    assert_eq!(after["general"]["show_menu_bar_icon"], false);
}

#[tokio::test]
async fn engine_info_returns_the_live_summary_not_the_handshake_payload() {
    let mut server = start_server().await;

    let value = server
        .client
        .call(method::ENGINE_INFO, json!({}))
        .await
        .unwrap();

    assert_eq!(value["role"], "daemon");
    assert_eq!(
        value["pid"].as_u64(),
        Some(u64::from(std::process::id())),
        "the pid must be the engine's"
    );
    assert!(value["uptime_ms"].is_u64(), "got: {value}");
    assert_eq!(value["tunnel_count"], 0);

    // `EngineInfoResponse` is not `EngineInfo` — mixing the two up would
    // ship the wrong shape to the CLI.
    assert!(value.get("protocol").is_none(), "got: {value}");
    assert!(value.get("started_at").is_none(), "got: {value}");
}

#[tokio::test]
async fn engine_shutdown_is_refused_for_the_gui_role() {
    let mut server = start_server_with_role("gui").await;
    let err = server
        .client
        .call(method::ENGINE_SHUTDOWN, json!({}))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("daemon"),
        "the error must say which role accepts the call, got: {err}"
    );
}

#[tokio::test]
async fn engine_shutdown_stops_the_server() {
    let mut server = start_server_with_role("daemon").await;

    let value = server
        .client
        .call(method::ENGINE_SHUTDOWN, json!({}))
        .await
        .unwrap();
    assert!(value.is_null(), "got: {value}");

    // The accept loop stops — a new connection must be refused. The socket
    // file itself stays (the daemon removes it on its way out), so the
    // failure has to be "connection refused", not "no such file".
    for _ in 0..100 {
        match tokio::net::UnixStream::connect(&server.socket).await {
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return,
            Err(e) => panic!("the socket file must still be there — got {e}"),
            Ok(_) => {}
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the server kept accepting connections after engine_shutdown");
}

#[tokio::test]
async fn the_socket_file_is_private() {
    let server = start_server().await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&server.socket).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o777,
            0o600,
            "the engine socket must be 0600 (spec §5.4)"
        );
    }
}

#[test]
fn generate_token_is_random_hex() {
    let a = generate_token();
    let b = generate_token();
    assert_eq!(a.len(), 64, "32 bytes, hex-encoded");
    assert!(
        a.chars().all(|c| c.is_ascii_hexdigit()),
        "the token must be hex, got: {a}"
    );
    assert_ne!(a, b, "two tokens must not collide");
}
