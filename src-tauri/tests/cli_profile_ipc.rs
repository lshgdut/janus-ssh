#![cfg(unix)]
//! `profile` 子命令走 IPC 的路径。
//!
//! 引擎在跑的时候，CLI 不碰 `profiles.json` —— 它问引擎，引擎写文件。
//! 这条路径必须有测试：离线路径和 IPC 路径一旦漂移，只有这里能发现。
//!
//! 整个文件是 `#[cfg(unix)]`：`ipc::client` / `ipc::server` 只在 Unix 上存在
//! （Windows 的 TCP 传输还没实现）。

mod support;

use janus_ssh_lib::cli::engine_link::EngineLink;
use janus_ssh_lib::cli::run;
use janus_ssh_lib::error::AppError;
use janus_ssh_lib::ipc::endpoint::{Endpoint, ENDPOINT_VERSION};
use janus_ssh_lib::ipc::PROTOCOL_VERSION;
use support::{env_guard, Engine};
use std::time::Duration;

#[test]
fn the_cli_asks_the_engine_when_one_is_running() {
    let _guard = env_guard();
    let engine = Engine::start();

    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // --- add：走 IPC ---
    let add = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "add".to_string(),
        "--name".to_string(),
        "ipc-demo".to_string(),
        "--host".to_string(),
        "localhost".to_string(),
        "--forward".to_string(),
        "8080:80".to_string(),
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    // --- 引擎把 profile 写进了文件 ---
    let raw = std::fs::read_to_string(engine.data_dir.path().join("profiles.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(written["profiles"][0]["name"], "ipc-demo");

    // --- list 走 IPC：引擎的内存态里有这个 profile ---
    // 引擎的 `list_profiles` 读的是它自己的缓存 —— CLI 如果是直接写文件，
    // 这里就会是空的。所以这条断言正是"add 走了 IPC"的证据。
    let list = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "list".to_string(),
    ]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("ipc-demo"), "stdout: {}", list.stdout);

    // --- show ---
    let show = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "show".to_string(),
        "ipc-demo".to_string(),
    ]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    assert!(show.stdout.contains("name: ipc-demo"), "stdout: {}", show.stdout);

    // --- edit：走 IPC ---
    let edit = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "edit".to_string(),
        "ipc-demo".to_string(),
        "--set".to_string(),
        "name=ipc-renamed".to_string(),
        "--set".to_string(),
        "behavior.auto_reconnect=false".to_string(),
    ]);
    assert_eq!(edit.exit_code, 0, "stderr: {}", edit.stderr);

    // --- 改动真的落到了引擎那边 ---
    // 引擎写文件，CLI 不碰 —— 所以读到的必须是**改过**的名字。只断言退出码
    // 的话，"edit 什么都没做"也会是绿的。
    let raw = std::fs::read_to_string(engine.data_dir.path().join("profiles.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        written["profiles"][0]["name"], "ipc-renamed",
        "the edit must have reached the engine: {raw}"
    );
    assert_eq!(written["profiles"][0]["behavior"]["auto_reconnect"], false);

    // --- rm --yes：走 IPC ---
    let rm = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "rm".to_string(),
        "ipc-renamed".to_string(),
        "--yes".to_string(),
    ]);
    assert_eq!(rm.exit_code, 0, "stderr: {}", rm.stderr);

    let raw = std::fs::read_to_string(engine.data_dir.path().join("profiles.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(
        written["profiles"].as_array().unwrap().is_empty(),
        "the engine must have removed the profile: {raw}"
    );

    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// 引擎在跑，但**它拒绝了我们的握手** —— CLI 绝不能把这件事当成"没有引擎"。
#[test]
fn a_live_engine_that_rejects_our_token_keeps_its_registration() {
    let _guard = env_guard();
    let engine = Engine::start();

    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // CLI 手里的 endpoint 文件带着一个引擎不认的 token（版本错位时的典型
    // 情况）。引擎**在跑**，只是不认我们。
    engine.rewrite_endpoint(|e| e.token = "not-the-real-token".into());

    // --- 探测引擎：报错，不是"没有引擎" ---
    let rt = tokio::runtime::Runtime::new().unwrap();
    let err = rt.block_on(EngineLink::open_existing()).unwrap_err();
    match &err {
        AppError::Remote { kind, .. } => {
            assert_eq!(kind, "InvalidToken", "got: {err:?}");
        }
        other => panic!("expected a handshake rejection, got {other:?}"),
    }

    // --- 登记文件必须还在 ---
    // 删掉它会让这个**活着的**引擎对所有别的客户端都不可发现。
    assert!(
        engine.endpoint_path().exists(),
        "a live engine's registration must not be deleted"
    );

    // --- CLI 拒绝写盘 ---
    let outcome = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "add".to_string(),
        "--name".to_string(),
        "refused".to_string(),
        "--host".to_string(),
        "localhost".to_string(),
        "--forward".to_string(),
        "8080:80".to_string(),
    ]);
    assert_eq!(outcome.exit_code, 1, "stderr: {}", outcome.stderr);
    assert!(
        outcome.stderr.contains("refused the connection"),
        "stderr: {}",
        outcome.stderr
    );
    assert_eq!(outcome.kind.as_deref(), Some("InvalidToken"));
    assert!(
        !engine.data_dir.path().join("profiles.json").exists(),
        "the CLI must not write the profiles behind the engine's back"
    );

    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// 引擎在跑，但**协议版本对不上** —— 和 token 不对一样，引擎是在的。
#[test]
fn a_live_engine_that_speaks_another_protocol_keeps_its_registration() {
    let _guard = env_guard();
    let engine = Engine::start();

    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // CLI 说另一个协议版本 —— 真客户端、真服务端、真拒绝帧，只是版本不对。
    let rt = tokio::runtime::Runtime::new().unwrap();
    let err = rt
        .block_on(EngineLink::open_existing_with_protocol(PROTOCOL_VERSION + 1))
        .unwrap_err();
    match &err {
        AppError::Remote { kind, .. } => {
            assert_eq!(kind, "ProtocolMismatch", "got: {err:?}");
        }
        other => panic!("expected a handshake rejection, got {other:?}"),
    }

    // --- 登记文件必须还在 ---
    // 删掉它会让这个**活着的**引擎对所有别的客户端都不可发现。
    assert!(
        engine.endpoint_path().exists(),
        "a live engine's registration must not be deleted"
    );

    // --- 引擎还活着：说当前协议版本的 CLI 照旧能连上它 ---
    // 同一个登记文件 —— 刚才连不上的只是"说错版本"的那一个客户端。
    let outcome = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "add".to_string(),
        "--name".to_string(),
        "still-here".to_string(),
        "--host".to_string(),
        "localhost".to_string(),
    ]);
    assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
    let raw = std::fs::read_to_string(engine.data_dir.path().join("profiles.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(written["profiles"][0]["name"], "still-here");

    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// 引擎**没了**，只留下一个陈旧的登记文件 —— 这才是可以删掉它的情况。
#[test]
fn a_dead_engines_stale_registration_is_cleaned_up() {
    let _guard = env_guard();
    let engine = Engine::start();

    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // 引擎死了，socket 没了，登记文件还在。
    let dead = engine.dead_socket();
    engine.rewrite_endpoint(|e| e.addr = dead);

    let rt = tokio::runtime::Runtime::new().unwrap();
    let link = rt.block_on(EngineLink::open_existing()).unwrap();
    assert!(link.is_none(), "a dead engine must not be reported as running");
    assert!(
        !engine.endpoint_path().exists(),
        "the stale registration must be removed"
    );

    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// 登记文件指向一个**根本不存在的** socket —— 这是唯一该删登记的路径。
#[test]
fn a_registration_pointing_at_a_missing_socket_is_cleaned_up() {
    let _guard = env_guard();
    let data_dir = tempfile::tempdir().unwrap();
    let socket_dir = tempfile::tempdir().unwrap();
    let missing = socket_dir.path().join("never-existed.sock");

    let run_dir = data_dir.path().join("run");
    write_registration(&run_dir, &missing);

    std::env::set_var("JANUS_DATA_DIR", data_dir.path());

    let rt = tokio::runtime::Runtime::new().unwrap();
    let link = rt.block_on(EngineLink::open_existing()).unwrap();
    assert!(
        link.is_none(),
        "a socket that does not exist must not be reported as running"
    );
    assert!(
        !run_dir.join("engine.json").exists(),
        "the stale registration must be removed"
    );

    std::env::remove_var("JANUS_DATA_DIR");
}

/// 对端接受了连接，却在握手中途挂掉 —— 它一刻钟前还活着。
///
/// 这是**不能**删登记的情况：注册文件指向一个还在（或者刚刚还在）的引擎，
/// 删掉它会让别的客户端再也找不到这个引擎；CLI 要是接着离线写盘，引擎的
/// 内存副本和磁盘就成了两个写者 —— 静默分叉。
#[test]
fn a_peer_that_dies_during_the_handshake_keeps_its_registration() {
    let _guard = env_guard();
    let data_dir = tempfile::tempdir().unwrap();
    let socket_dir = tempfile::tempdir().unwrap();
    let socket = socket_dir.path().join("engine.sock");
    let _peer = DyingPeer::start(&socket);

    let run_dir = data_dir.path().join("run");
    write_registration(&run_dir, &socket);

    std::env::set_var("JANUS_DATA_DIR", data_dir.path());

    // --- 探测引擎：报错，不是"没有引擎" ---
    let rt = tokio::runtime::Runtime::new().unwrap();
    let err = rt.block_on(EngineLink::open_existing()).unwrap_err();
    match &err {
        AppError::EngineUnreachable { .. } => {}
        other => panic!("expected EngineUnreachable, got {other:?}"),
    }

    // --- 登记文件必须还在 ---
    assert!(
        run_dir.join("engine.json").exists(),
        "a peer that hung up mid-handshake is not proof that the engine is gone"
    );

    // --- CLI 拒绝写盘 ---
    let outcome = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "add".to_string(),
        "--name".to_string(),
        "half-open".to_string(),
        "--host".to_string(),
        "localhost".to_string(),
    ]);
    assert_eq!(outcome.exit_code, 1, "stderr: {}", outcome.stderr);
    assert_eq!(outcome.kind.as_deref(), Some("EngineUnreachable"));
    assert!(
        !data_dir.path().join("profiles.json").exists(),
        "the CLI must not write the profiles behind the engine's back"
    );

    std::env::remove_var("JANUS_DATA_DIR");
}

/// 写一份指向 `addr` 的登记文件 —— 引擎注册自己的方式。
fn write_registration(run_dir: &std::path::Path, addr: &std::path::Path) {
    std::fs::create_dir_all(run_dir).unwrap();
    Endpoint {
        version: ENDPOINT_VERSION,
        pid: std::process::id(),
        role: "daemon".into(),
        transport: "unix".into(),
        addr: addr.to_string_lossy().into_owned(),
        token: "any-token".into(),
        started_at: chrono::Utc::now(),
    }
    .write(run_dir)
    .unwrap();
}

/// 一个"接了就挂"的对端：接受连接，然后立刻断开，什么都不说。
///
/// 它模拟的是"引擎在握手中途死掉"—— 对端刚刚接受了连接，所以它一刻钟前
/// 还活着。**每一次**连接都这样：探测一次，CLI 再连一次。
struct DyingPeer {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl DyingPeer {
    fn start(socket: &std::path::Path) -> DyingPeer {
        let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
        // 非阻塞 + 轮询：这样线程可以在测试结束时干净地退出。
        listener.set_nonblocking(true).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_stop = stop.clone();
        let handle = std::thread::spawn(move || {
            while !worker_stop.load(std::sync::atomic::Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => drop(stream),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        DyingPeer {
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for DyingPeer {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
