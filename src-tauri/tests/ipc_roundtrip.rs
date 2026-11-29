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
use janus_ssh_lib::ipc::endpoint::Endpoint;
use janus_ssh_lib::ipc::method;
use janus_ssh_lib::ipc::server::{bind_unix, generate_token, serve, ServerContext};
use janus_ssh_lib::ipc::ServerFrame;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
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
    start_server_with_callback(role, None).await
}

/// Start a server that reports every mutating call to `on_mutated`.
///
/// The GUI role uses that callback to push a `janus:state-changed` event to
/// the frontend (spec §9.3) — it is the whole mechanism by which a change
/// made in a terminal reaches the open window.
async fn start_server_with_callback(
    role: &str,
    on_mutated: Option<Box<dyn Fn(&str) + Send + Sync>>,
) -> TestServer {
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
        on_mutated,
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
    // 断言 `kind` 本身，不只是 Display 文本：`Remote` 的 Display 是
    // "remote error: {message}" —— 不管 kind 是什么都能通过，所以只断言
    // 文本的话，把整个 kind 映射删掉这个测试照样是绿的。
    match err {
        AppError::Remote { kind, detail, .. } => {
            assert_eq!(
                kind, "InvalidToken",
                "a wrong token must be its own kind, not a generic rejection"
            );
            assert!(
                detail.is_none(),
                "a rejection carries no structured error: {detail:?}"
            );
        }
        other => panic!("expected a remote rejection, got {other:?}"),
    }
}

#[tokio::test]
async fn a_protocol_mismatch_is_reported_with_its_own_kind() {
    let server = start_server().await;

    // `IpcClient::connect_unix` 永远说当前的协议版本，所以版本不匹配这条
    // 路径只能用 `connect_unix_with_protocol` 走通 —— 走的是真的客户端、
    // 真的服务端、真的拒绝帧，只是客户端说的版本不对。
    let err = IpcClient::connect_unix_with_protocol(
        &server.socket,
        TEST_TOKEN,
        janus_ssh_lib::ipc::PROTOCOL_VERSION + 1,
    )
    .await
    .unwrap_err();

    match err {
        AppError::Remote { kind, detail, .. } => {
            assert_eq!(
                kind, "ProtocolMismatch",
                "a protocol mismatch must be its own kind, not a generic rejection"
            );
            assert!(
                detail.is_none(),
                "a rejection carries no structured error: {detail:?}"
            );
        }
        other => panic!("expected a remote rejection, got {other:?}"),
    }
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
async fn a_mutating_call_is_reported_so_the_gui_can_refresh() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder = seen.clone();
    let mut server = start_server_with_callback(
        "gui",
        Some(Box::new(move |method: &str| {
            recorder.lock().unwrap().push(method.to_string());
        })),
    )
    .await;

    // A read changes nothing — it must not report a mutation.
    server.client.call(method::LIST_PROFILES, json!({})).await.unwrap();

    server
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

    // The callback runs after the reply is written, so it can lag a little.
    for _ in 0..100 {
        let reported = seen.lock().unwrap().len();
        if reported > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let reported = seen.lock().unwrap().clone();
    assert_eq!(
        reported,
        vec![method::CREATE_PROFILE.to_string()],
        "only the mutating call may be reported"
    );
}

#[tokio::test]
async fn a_failed_mutation_is_not_reported() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder = seen.clone();
    let mut server = start_server_with_callback(
        "gui",
        Some(Box::new(move |method: &str| {
            recorder.lock().unwrap().push(method.to_string());
        })),
    )
    .await;

    let missing = uuid::Uuid::new_v4().to_string();
    let err = server
        .client
        .call(method::DELETE_PROFILE, json!({ "id": missing }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("profile not found"), "got: {err}");

    // Give the server the time it would need to report it.
    tokio::time::sleep(Duration::from_millis(100)).await;

    let reported = seen.lock().unwrap().clone();
    assert!(
        reported.is_empty(),
        "a call that changed nothing must not be reported: {reported:?}"
    );
}

/// The GUI is an engine the CLI has to be able to find — the endpoint file
/// is the only thing that says where to connect and how to authenticate
/// (spec §4.3).
#[tokio::test]
async fn the_gui_role_registers_itself_for_the_cli() {
    let run_dir = tempfile::tempdir().unwrap();
    let data_dir = tempfile::tempdir().unwrap();
    let svc = janus_ssh_lib::engine::bootstrap(data_dir.path()).await.unwrap();

    let (_listener, ctx) = janus_ssh_lib::ipc::server::register(
        Arc::new(svc),
        janus_ssh_lib::ipc::role::GUI,
        run_dir.path(),
        None,
    )
    .unwrap();

    let endpoint = Endpoint::read(run_dir.path()).unwrap();
    assert_eq!(endpoint.role, "gui");
    assert_eq!(endpoint.pid, std::process::id());
    assert_eq!(endpoint.transport, "unix");
    // The token in the file is the one the server expects — otherwise the
    // CLI would be turned away at the handshake.
    assert_eq!(endpoint.token, ctx.token);
    assert!(!endpoint.token.is_empty());
    // The address must be the socket that is actually listening.
    let socket = run_dir.path().join(janus_ssh_lib::ipc::SOCKET_FILE);
    assert_eq!(endpoint.addr, socket.display().to_string());
    assert!(socket.exists(), "the socket must be there when the file is");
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

    // 这个列表是硬编码的字面量：第 17 个方法常量不会被这条测试覆盖
    // （多出来的那个常量不在列表里）。`tests/ipc_endpoint.rs` 的
    // `the_method_constants_match_the_wire_vocabulary` 会把常量数组和字面量
    // 数组钉在一起 —— 两条测试一起兜住"每个方法都有分派分支"。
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
        //
        // 断言有两层：
        // 1. 服务端**确实回答了** —— 服务端死了的话 `call` 返回的是
        //    `AppError::Io`，那不是"方法没实现"而是测试环境坏了，必须红。
        //    （旧写法只查 "是不是 UnknownMethod"，服务端死了会静默通过。）
        // 2. 回答里没有 "UnknownMethod" —— 无论是 kind 还是 detail。
        match server.client.call(m, json!({})).await {
            Ok(_) => {}
            Err(AppError::Remote { kind, detail, .. }) => {
                assert_ne!(
                    kind, "UnknownMethod",
                    "method `{m}` has no dispatch branch"
                );
                assert!(
                    !matches!(detail.as_deref(), Some(AppError::UnknownMethod { .. })),
                    "method `{m}` has no dispatch branch"
                );
            }
            Err(other) => panic!("the server did not answer for `{m}`: {other:?}"),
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

/// 没人监听的 socket —— 引擎没了，客户端必须说"没人监听"而不是"IO 出错"。
///
/// 这个分类很重要：只有"没人监听"才允许 CLI 删掉引擎的登记文件。
#[tokio::test]
async fn a_socket_nobody_listens_on_is_reported_as_not_listening() {
    // socket 文件还在，但上面没有 accept —— 引擎死了，登记文件还在。
    // 用 `std` 的 listener：它被丢掉时**不会**删掉 socket 文件。
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("engine.sock");
    {
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    }
    assert!(
        socket.exists(),
        "the socket file must still be there — the connection has to be *refused*, not missing"
    );

    let err = IpcClient::connect_unix(&socket, TEST_TOKEN)
        .await
        .unwrap_err();
    match err {
        AppError::EngineNotListening { path, .. } => {
            assert!(path.ends_with("engine.sock"), "got: {path}");
        }
        other => panic!("expected EngineNotListening, got {other:?}"),
    }
}

/// 根本不存在 socket 路径 —— 也是"没人监听"。
#[tokio::test]
async fn a_missing_socket_path_is_reported_as_not_listening() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("never-existed.sock");

    let err = IpcClient::connect_unix(&missing, TEST_TOKEN)
        .await
        .unwrap_err();
    match err {
        AppError::EngineNotListening { path, .. } => {
            assert!(path.ends_with("never-existed.sock"), "got: {path}");
        }
        other => panic!("expected EngineNotListening, got {other:?}"),
    }
}

/// 对端接受了连接，却在握手中途挂掉 —— 它一刻钟前还活着。
///
/// 这种失败**不能**被当成"引擎没了"：对端刚刚接受了我们的连接，说明它
/// 还在。客户端必须把它留成握手阶段的 `AppError::Io`，CLI 才不会删掉一个
/// 活引擎的登记文件、然后在它背后写盘。
#[tokio::test]
async fn a_peer_that_hangs_up_mid_handshake_is_not_a_dead_engine() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("engine.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let peer = tokio::spawn(async move {
        // 接受连接，然后什么都不说就挂断。
        let (stream, _) = listener.accept().await.unwrap();
        drop(stream);
    });

    let err = IpcClient::connect_unix(&socket, TEST_TOKEN)
        .await
        .unwrap_err();
    peer.await.unwrap();

    match err {
        AppError::Io { .. } => {}
        other => panic!("a broken handshake must stay an Io error, got {other:?}"),
    }
}
