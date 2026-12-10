//! The generation guards — the two races between a start and a stop.
//!
//! The engine's **generation counter** names the live ssh process of a
//! profile. Two paths have to respect it, and both of them used to walk
//! straight past it:
//!
//! - **I1 — the manual start.** `start()` used to launch the ssh process
//!   without a generation check, so a manual start that landed while a
//!   reconnect was on its way spawned a **second** ssh process. The first
//!   one was orphaned: nobody watched it, and it kept holding its local
//!   ports.
//!
//! - **I2 — the stop.** A stop that could not finish (the ssh process
//!   refused to die) wrote `Error` over the tunnel — **even when the
//!   tunnel had been restarted in the meantime**. A live tunnel that says
//!   `Error` looks idle to the daemon's idle watchdog, which walks away
//!   from it and takes the ssh process with it.
//!
//! The fix is the same in both places: the state and the generation are
//! read **together**, under the same locks, and the write is guarded by
//! the generation that was read.

#![cfg(unix)]

use janus_ssh_lib::domain::TunnelState;
use janus_ssh_lib::error::AppError;
use janus_ssh_lib::persistence::atomic_json_store::AtomicJsonStore;
use janus_ssh_lib::persistence::managed_pid_dao::{JsonManagedPIDDAO, ManagedPIDDAO};
use janus_ssh_lib::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use janus_ssh_lib::persistence::project_dao::{JsonProjectDAO, ProjectDAO};
use janus_ssh_lib::persistence::settings_dao::{JsonSettingsDAO, SettingsDAO};
use janus_ssh_lib::services::services_container::ServicesContainer;
use janus_ssh_lib::ssh::ssh_command_builder::SshCommand;
use janus_ssh_lib::ssh::ssh_process_manager::{SshProcessHandle, SshProcessManaging};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use uuid::Uuid;

/// Write a profile with one forward.
fn write_profile(dir: &Path, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    let now = chrono::Utc::now().to_rfc3339();
    let profile = serde_json::json!({
        "id": id.to_string(),
        "name": name,
        "ssh_host_alias": "localhost",
        "forwards": [{
            "id": Uuid::new_v4().to_string(),
            "local_host": "127.0.0.1",
            "local_port": 18080,
            "remote_host": "127.0.0.1",
            "remote_port": 80,
            "label": serde_json::Value::Null,
        }],
        "behavior": {
            "enabled": true,
            "auto_reconnect": false,
            "auto_start": false,
        },
        "created_at": now,
        "updated_at": now,
    });
    let envelope = serde_json::json!({ "version": 1, "profiles": [profile] });
    std::fs::write(
        dir.join("profiles.json"),
        serde_json::to_string_pretty(&envelope).unwrap(),
    )
    .unwrap();
    id
}

/// An engine with a ssh manager of our own.
async fn engine_with(dir: &Path, manager: Arc<dyn SshProcessManaging>) -> ServicesContainer {
    let store = AtomicJsonStore::new(dir).await.unwrap();
    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let settings_dao: Arc<dyn SettingsDAO> = Arc::new(JsonSettingsDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store.clone()));
    let managed_pid_dao: Arc<dyn ManagedPIDDAO> = Arc::new(JsonManagedPIDDAO::new(store));
    ServicesContainer::bootstrap(profile_dao, settings_dao, managed_pid_dao, project_dao, manager)
        .await
        .unwrap()
}

/// A ssh manager whose **first** launch waits for the test.
///
/// It is the shape of the race the manual start has to survive: the
/// launch has announced itself — the generation is bumped, the tunnel
/// says `Starting` — and the ssh process is on its way up.
struct SlowSshManager {
    launches: Arc<AtomicUsize>,
    /// The first launch waits for this.
    gate: Arc<Notify>,
}

impl SlowSshManager {
    fn new() -> (Arc<AtomicUsize>, Arc<Notify>, Arc<SlowSshManager>) {
        let launches = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());
        let manager = Arc::new(SlowSshManager {
            launches: launches.clone(),
            gate: gate.clone(),
        });
        (launches, gate, manager)
    }
}

#[async_trait::async_trait]
impl SshProcessManaging for SlowSshManager {
    async fn launch(
        &self,
        profile_id: Uuid,
        _cmd: SshCommand,
    ) -> Result<SshProcessHandle, AppError> {
        let n = self.launches.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            // The first launch waits for the test — the ssh process is
            // "on its way up".
            self.gate.notified().await;
        }
        // The channel is never written to: the process never "ends".
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        Ok(SshProcessHandle {
            id: profile_id,
            pid: None,
            events: rx,
        })
    }
    async fn terminate(&self, _profile_id: Uuid) -> Result<(), AppError> {
        Ok(())
    }
    async fn terminate_pid(&self, _profile_id: Uuid, _pid: i32) -> Result<(), AppError> {
        Ok(())
    }
    async fn terminate_all(&self) -> Result<(), AppError> {
        Ok(())
    }
}

/// A manual start must not spawn a second ssh process while a launch is
/// on its way.
///
/// The sequence:
///
/// 1. a start is on its way — the generation is bumped and the ssh
///    process is coming up,
/// 2. the user starts the tunnel **again** (the GUI/API path — the CLI
///    has its own guard),
/// 3. the second start must not spawn a second ssh process.
///
/// Without the guard there are **two** ssh processes for one profile:
/// the first one is orphaned — nobody watches it, and it holds its local
/// ports for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_manual_start_does_not_spawn_a_second_process() {
    let dir = tempfile::tempdir().unwrap();
    let profile_id = write_profile(dir.path(), "demo");
    let (launches, gate, manager) = SlowSshManager::new();
    let engine = engine_with(dir.path(), manager).await;

    // (1) The start is on its way — and it stays there.
    let first = tokio::spawn({
        let service = engine.tunnel_service.clone();
        async move { service.start(profile_id).await }
    });

    // Wait until the launch is really under way.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while launches.load(Ordering::SeqCst) == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the launch never started"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let tunnel = engine.tunnel_service.get(&profile_id).await.expect("a tunnel");
    assert_eq!(
        tunnel.state,
        TunnelState::Starting,
        "the launch is announced: {tunnel:?}"
    );

    // (2) The user starts the tunnel again.
    engine.tunnel_service.start(profile_id).await.unwrap();

    // (3) **No second ssh process.**
    assert_eq!(
        launches.load(Ordering::SeqCst),
        1,
        "the second start did not spawn a second ssh process"
    );

    // The tunnel that is coming up is the one the user gets.
    gate.notify_one();
    first.await.unwrap().expect("the first start");
    let tunnel = engine.tunnel_service.get(&profile_id).await.expect("a tunnel");
    assert_eq!(tunnel.state, TunnelState::Running, "the tunnel is up: {tunnel:?}");
}

/// A stop that runs into a restart must not close the live tunnel out.
///
/// The sequence:
///
/// 1. the tunnel is up — and its ssh process refuses to die (the process
///    manager never reports the exit), so a stop of it times out,
/// 2. the user starts the tunnel again while the stop is waiting,
/// 3. the stop gives up — and it must **not** write `Error` over the
///    tunnel that step 2 brought up.
///
/// A live tunnel that says `Error` looks idle to the daemon's idle
/// watchdog: it walks away from it and takes the ssh process with it.
/// The next start would then orphan it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_times_out_does_not_close_out_a_restarted_tunnel() {
    let dir = tempfile::tempdir().unwrap();
    let profile_id = write_profile(dir.path(), "demo");
    let engine = engine_with(dir.path(), Arc::new(SilentSshManager)).await;

    // (1) The tunnel is up — and its process never reports its exit.
    engine.tunnel_service.start(profile_id).await.unwrap();
    let tunnel = engine.tunnel_service.get(&profile_id).await.expect("a tunnel");
    assert_eq!(tunnel.state, TunnelState::Running, "{tunnel:?}");

    // The stop starts and waits for the process to go away.
    let stop = tokio::spawn({
        let service = engine.tunnel_service.clone();
        async move { service.stop(profile_id).await }
    });

    // Wait until the stop has marked the tunnel as stopping.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let state = engine.tunnel_service.get(&profile_id).await.map(|t| t.state);
        if state == Some(TunnelState::Stopping) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the stop never marked the tunnel: {state:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // (2) The user starts the tunnel again.
    engine.tunnel_service.start(profile_id).await.unwrap();
    let restarted = engine.tunnel_service.get(&profile_id).await.expect("a tunnel");
    assert_eq!(
        restarted.state,
        TunnelState::Running,
        "the tunnel was started again: {restarted:?}"
    );

    // (3) The stop gives up — the process never reports its exit, so it
    // waits out its whole timeout.
    let outcome = stop.await.expect("the stop task");
    assert!(
        outcome.is_err(),
        "the stop could not be carried out — it says so"
    );

    // **The live tunnel is untouched.**
    let after = engine.tunnel_service.get(&profile_id).await.expect("a tunnel");
    assert_eq!(
        after.state,
        TunnelState::Running,
        "the live tunnel was closed out by the stop: {after:?}"
    );
    assert!(
        janus_ssh_lib::cli::tunnel_is_running(&after),
        "the live tunnel counts as running: {after:?}"
    );
}

/// An ssh manager whose process never reports its exit.
///
/// The tunnel can therefore never reach `Stopped` — a stop of it times
/// out.
struct SilentSshManager;

#[async_trait::async_trait]
impl SshProcessManaging for SilentSshManager {
    async fn launch(
        &self,
        profile_id: Uuid,
        _cmd: SshCommand,
    ) -> Result<SshProcessHandle, AppError> {
        // The channel is never written to: the process never "ends".
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        Ok(SshProcessHandle {
            id: profile_id,
            pid: None,
            events: rx,
        })
    }
    async fn terminate(&self, _profile_id: Uuid) -> Result<(), AppError> {
        Ok(())
    }
    async fn terminate_pid(&self, _profile_id: Uuid, _pid: i32) -> Result<(), AppError> {
        Ok(())
    }
    async fn terminate_all(&self) -> Result<(), AppError> {
        Ok(())
    }
}
