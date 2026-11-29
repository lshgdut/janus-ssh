#![cfg(unix)]
//! A running engine, for the IPC tests.
//!
//! The CLI builds a runtime of its own, and `Runtime::block_on` panics when
//! called from inside another runtime — so the engine cannot share the
//! test's runtime, and the test cannot be a `#[tokio::test]`.
//!
//! Shared by every test file that needs an engine on the other end of a
//! socket (`cli_profile_ipc.rs`, `cli_settings_ipc.rs`).
//!
//! Every test file compiles this module on its own, and not every file uses
//! every helper — the unused ones would warn otherwise.
#![allow(dead_code)]

use janus_ssh_lib::ipc::endpoint::{Endpoint, ENDPOINT_VERSION};
use janus_ssh_lib::ipc::server::{bind_unix, generate_token, serve, ServerContext};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

/// `JANUS_DATA_DIR` is a **process-wide** environment variable — the tests
/// in one file cannot run in parallel. Every test that touches it takes
/// this lock first.
static ENV: Mutex<()> = Mutex::new(());

/// Take the environment lock, ignoring a poisoned one.
pub fn env_guard() -> std::sync::MutexGuard<'static, ()> {
    ENV.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A running engine, on its own thread with its own runtime.
pub struct Engine {
    pub data_dir: tempfile::TempDir,
    socket_dir: tempfile::TempDir,
    shutdown: watch::Sender<bool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    /// Start an engine and wait until it has announced itself.
    pub fn start() -> Engine {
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

        let engine = Engine {
            data_dir,
            socket_dir,
            shutdown,
            handle: Some(handle),
        };
        engine.wait_for_endpoint();
        engine
    }

    /// Wait until the engine has announced itself.
    pub fn wait_for_endpoint(&self) {
        let path = self.endpoint_path();
        for _ in 0..500 {
            if path.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the engine never wrote its endpoint file");
    }

    /// The engine's registration file.
    pub fn endpoint_path(&self) -> PathBuf {
        self.data_dir.path().join("run").join("engine.json")
    }

    /// Rewrite the registration file — as if the CLI's copy were stale.
    pub fn rewrite_endpoint(&self, change: impl FnOnce(&mut Endpoint)) {
        let run_dir = self.data_dir.path().join("run");
        let mut endpoint = Endpoint::read(&run_dir).unwrap();
        change(&mut endpoint);
        endpoint.write(&run_dir).unwrap();
    }

    /// A socket path nothing listens on.
    pub fn dead_socket(&self) -> String {
        self.socket_dir
            .path()
            .join("dead.sock")
            .to_string_lossy()
            .into_owned()
    }

    /// Stop the engine and wait for its thread to finish.
    pub fn stop(mut self) {
        let _ = self.shutdown.send(true);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
