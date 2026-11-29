#![cfg(unix)]
//! `profile` 子命令走 IPC 的路径。
//!
//! 引擎在跑的时候，CLI 不碰 `profiles.json` —— 它问引擎，引擎写文件。
//! 这条路径必须有测试：离线路径和 IPC 路径一旦漂移，只有这里能发现。
//!
//! 整个文件是 `#[cfg(unix)]`：`ipc::client` / `ipc::server` 只在 Unix 上存在
//! （Windows 的 TCP 传输还没实现）。

use janus_ssh_lib::cli::run;
use janus_ssh_lib::ipc::endpoint::{Endpoint, ENDPOINT_VERSION};
use janus_ssh_lib::ipc::server::{bind_unix, generate_token, serve, ServerContext};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// A running engine, on its own thread with its own runtime.
///
/// The CLI builds a runtime of its own, and `Runtime::block_on` panics when
/// called from inside another runtime — so the engine cannot share the test's
/// runtime, and the test cannot be a `#[tokio::test]`.
struct Engine {
    data_dir: tempfile::TempDir,
    _socket_dir: tempfile::TempDir,
    shutdown: watch::Sender<bool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    fn start() -> Engine {
        let data_dir = tempfile::tempdir().unwrap();
        let socket_dir = tempfile::tempdir().unwrap();
        let socket = socket_dir.path().join("engine.sock");
        let data_path = data_dir.path().to_path_buf();

        let (shutdown, shutdown_rx) = watch::channel(false);
        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async move {
                let svc = janus_ssh_lib::engine::bootstrap(&data_path).await.unwrap();
                let listener = bind_unix(&socket).unwrap();
                let token = generate_token();
                let ctx = Arc::new(ServerContext {
                    engine: Arc::new(svc),
                    role: "daemon".into(),
                    started_at: chrono::Utc::now(),
                    token: token.clone(),
                    on_mutated: None,
                });

                // Wait for the socket to exist before announcing the endpoint
                // — the CLI connects the moment it sees the endpoint file.
                for _ in 0..200 {
                    if socket.exists() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }

                Endpoint {
                    version: ENDPOINT_VERSION,
                    pid: std::process::id(),
                    role: "daemon".into(),
                    transport: "unix".into(),
                    addr: socket.to_string_lossy().into_owned(),
                    token,
                    started_at: chrono::Utc::now(),
                }
                .write(&data_path.join("run"))
                .unwrap();

                serve(listener, ctx, shutdown_rx).await;
            });
        });

        Engine {
            data_dir,
            _socket_dir: socket_dir,
            shutdown,
            handle: Some(handle),
        }
    }

    /// Wait until the engine has announced itself.
    fn wait_for_endpoint(&self) {
        let path = self.data_dir.path().join("run").join("engine.json");
        for _ in 0..500 {
            if path.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the engine never wrote its endpoint file");
    }

    /// Stop the engine and wait for its thread to finish.
    fn stop(mut self) {
        let _ = self.shutdown.send(true);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn the_cli_asks_the_engine_when_one_is_running() {
    let engine = Engine::start();
    engine.wait_for_endpoint();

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
        "behavior.auto_reconnect=false".to_string(),
    ]);
    assert_eq!(edit.exit_code, 0, "stderr: {}", edit.stderr);

    // --- rm --yes：走 IPC ---
    let rm = run(vec![
        "janus-ssh".to_string(),
        "profile".to_string(),
        "rm".to_string(),
        "ipc-demo".to_string(),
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
