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
use std::sync::atomic::{AtomicUsize, Ordering};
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

/// The profile the fake engine hands out.
///
/// **Enabled** — the CLI checks `behavior.enabled` itself, so a disabled
/// profile would be refused long before the engine is reached.
fn demo_profile() -> serde_json::Value {
    serde_json::json!({
        "id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
        "name": "demo",
        "ssh_host_alias": "localhost",
        "forwards": [],
        "behavior": { "enabled": true, "auto_reconnect": false, "auto_start": false },
        "created_at": "2026-11-30T00:00:00Z",
        "updated_at": "2026-11-30T00:00:00Z",
    })
}

/// A **fake** engine — an IPC server that answers what the CLI asks.
///
/// The real engine answers `null` to `start_tunnel` when it **skips**
/// the start (a disabled profile). The CLI checks `behavior.enabled`
/// itself, so that answer is only reachable when the two disagree: the
/// profile was disabled after the CLI's check. This fake engine is that
/// case, made deterministic — it hands out an **enabled** profile and
/// answers `null` to `start_tunnel`.
///
/// It speaks the protocol well enough for the rest of the CLI as well:
/// `list_profiles` and `list_tunnels` are answered too.
pub struct FakeEngine {
    pub data_dir: tempfile::TempDir,
    socket_dir: tempfile::TempDir,
    shutdown: watch::Sender<bool>,
    handle: Option<std::thread::JoinHandle<()>>,
    calls: Arc<AtomicUsize>,
}

impl FakeEngine {
    /// A fake engine that registers itself at once.
    pub fn start() -> FakeEngine {
        let engine = FakeEngine::start_after(Duration::ZERO);
        engine.wait_for_endpoint();
        engine
    }

    /// A fake engine that registers itself **after** `delay`.
    ///
    /// The registration is what the CLI looks for, so a delay is what
    /// makes "the engine is not there yet" reachable — the window the
    /// daemon race lives in. The caller has to know the delay: the
    /// endpoint is **not** waited for.
    pub fn start_after(delay: Duration) -> FakeEngine {
        FakeEngine::spawn(None, delay)
    }

    /// A fake engine that registers itself `delay` after `trigger`
    /// appears.
    ///
    /// The trigger is the marker a stub daemon writes on its way out.
    /// Registering a moment **after** the daemon that lost the race
    /// died is what makes the CLI's re-probe the thing that finds the
    /// engine — the window the fix is about.
    pub fn start_when(trigger: PathBuf, delay: Duration) -> FakeEngine {
        FakeEngine::spawn(Some(trigger), delay)
    }

    /// The engine itself: bind the socket, wait, register.
    fn spawn(trigger: Option<PathBuf>, delay: Duration) -> FakeEngine {
        let data_dir = tempfile::tempdir().unwrap();
        let socket_dir = tempfile::tempdir().unwrap();
        let socket = socket_dir.path().join("engine.sock");
        let data_path = data_dir.path().to_path_buf();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_thread = calls.clone();
        let (shutdown, mut shutdown_rx) = watch::channel(false);

        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async move {
                let listener = tokio::net::UnixListener::bind(&socket).unwrap();
                if let Some(trigger) = trigger {
                    while !trigger.exists() {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                }
                tokio::time::sleep(delay).await;
                Endpoint {
                    version: ENDPOINT_VERSION,
                    pid: std::process::id(),
                    role: "daemon".into(),
                    transport: "unix".into(),
                    addr: socket.to_string_lossy().into_owned(),
                    token: "fake-engine-token".into(),
                    started_at: chrono::Utc::now(),
                }
                .write(&data_path.join("run"))
                .unwrap();

                loop {
                    tokio::select! {
                        _ = shutdown_rx.changed() => break,
                        accepted = listener.accept() => {
                            let (stream, _) = match accepted {
                                Ok(pair) => pair,
                                Err(_) => break,
                            };
                            let calls = calls_for_thread.clone();
                            tokio::spawn(serve_fake(stream, calls));
                        }
                    }
                }
            });
        });

        FakeEngine {
            data_dir,
            socket_dir,
            shutdown,
            handle: Some(handle),
            calls,
        }
    }

    /// How many calls the engine received.
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    /// Wait until the engine has announced itself.
    pub fn wait_for_endpoint(&self) {
        let path = self.data_dir.path().join("run").join("engine.json");
        for _ in 0..500 {
            if path.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the fake engine never wrote its endpoint file");
    }

    /// Stop the engine and wait for its thread to finish.
    pub fn stop(mut self) {
        let _ = self.shutdown.send(true);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Answer one connection: the handshake, then the calls the CLI makes.
///
/// `start_tunnel` is answered with `null` — **the skip**. The other two
/// calls the `tunnel` path makes are answered plainly.
async fn serve_fake(stream: tokio::net::UnixStream, calls: Arc<AtomicUsize>) {
    use janus_ssh_lib::ipc::method as methods;
    use janus_ssh_lib::ipc::{write_frame, ClientFrame, EngineInfo, ServerFrame, PROTOCOL_VERSION};
    use tokio::io::AsyncBufReadExt;

    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = tokio::io::BufReader::new(reader);
    let mut line = String::new();

    // The handshake.
    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
        return;
    }
    let hello_ok = ServerFrame::HelloOk {
        engine: EngineInfo {
            pid: std::process::id(),
            role: "daemon".into(),
            version: "0.4.0".into(),
            protocol: PROTOCOL_VERSION,
            started_at: chrono::Utc::now(),
        },
    };
    if write_frame(&mut writer, &hello_ok).await.is_err() {
        return;
    }

    loop {
        line.clear();
        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let frame: ClientFrame = match serde_json::from_str(line.trim()) {
            Ok(frame) => frame,
            Err(_) => continue,
        };
        let ClientFrame::Call { id, method, .. } = frame else {
            continue;
        };
        calls.fetch_add(1, Ordering::SeqCst);
        let value = match method.as_str() {
            methods::LIST_PROFILES => serde_json::json!([demo_profile()]),
            methods::LIST_TUNNELS => serde_json::json!([]),
            // **The skip** — the engine says "nothing was started".
            methods::START_TUNNEL => serde_json::Value::Null,
            _ => serde_json::Value::Null,
        };
        let reply = ServerFrame::Result {
            id,
            ok: true,
            value: Some(value),
            error: None,
        };
        if write_frame(&mut writer, &reply).await.is_err() {
            return;
        }
    }
}
