//! The tunnel lifecycle, exercised against a **fake ssh**.
//!
//! `JANUS_SSH_BIN` points the engine at a script that stands in for ssh:
//! it writes a line to a log (so the test can count how many processes were
//! started) and then sleeps. Nothing leaves the machine.
//!
//! What is verified here is the part the engine got wrong for a long time:
//!
//! - a stopped tunnel really kills its ssh process,
//! - the tunnel reaches `Stopped` — not `Stopping` forever,
//! - the PID registry is cleaned up,
//! - and a tunnel whose ssh process dies on its own is reported as failed
//!   **and brought back** — exactly once.
//!
//! `JANUS_SSH_BIN` is a **process-wide** environment variable, so the tests
//! in this file cannot run in parallel. Every test takes the lock first.

#![cfg(unix)]

use janus_ssh_lib::domain::{Tunnel, TunnelState};
use janus_ssh_lib::engine;
use janus_ssh_lib::posix::process_is_alive;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use uuid::Uuid;

/// Serializes the tests — they all write the same environment variable.
static ENV: Mutex<()> = Mutex::new(());

/// Take the environment lock, ignoring a poisoned one.
fn env_guard() -> std::sync::MutexGuard<'static, ()> {
    ENV.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A fake ssh: it logs that it started and then sleeps forever.
///
/// `exec` keeps the pid — the process the engine tracks **is** the `sleep`,
/// so a signal to it is a signal to the process the engine knows.
fn fake_ssh(dir: &Path) -> (PathBuf, PathBuf) {
    let script = dir.join("fake-ssh");
    let log = dir.join("fake-ssh.log");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho started >> \"{}\"\nexec sleep 300\n",
            log.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, log)
}

/// How many times the fake ssh was started.
fn start_count(log: &Path) -> usize {
    match std::fs::read_to_string(log) {
        Ok(text) => text.lines().filter(|l| l.trim() == "started").count(),
        Err(_) => 0,
    }
}

/// Wait until the fake ssh has been started `n` times.
///
/// Starting a shell script is not instant — the interpreter has to come up
/// before it writes anything — so the count is waited for, not assumed.
async fn wait_for_start_count(log: &Path, n: usize, timeout: Duration) -> usize {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let count = start_count(log);
        if count >= n || std::time::Instant::now() >= deadline {
            return count;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Write a profile with one forward and auto-reconnect on.
fn write_profile(dir: &Path, name: &str, auto_reconnect: bool) -> Uuid {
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
            "label": Value::Null,
        }],
        "behavior": {
            "enabled": true,
            "auto_reconnect": auto_reconnect,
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

/// The PID registry — a plain JSON array.
fn read_registry(dir: &Path) -> Vec<Value> {
    match std::fs::read_to_string(dir.join("managed_pids.json")) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// Wait for the tunnel to reach a state.
///
/// `Ok(None)` when the timeout passes — the caller decides what that means.
async fn wait_for_state(
    engine: &janus_ssh_lib::services::services_container::ServicesContainer,
    profile_id: Uuid,
    timeout: Duration,
    predicate: impl Fn(&Tunnel) -> bool,
) -> Option<Tunnel> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if let Some(tunnel) = engine.tunnel_service.get(&profile_id).await {
            if predicate(&tunnel) {
                return Some(tunnel);
            }
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Kill a process the hard way.
fn kill(pid: i32) {
    let status = std::process::Command::new("kill")
        .arg("-9")
        .arg(pid.to_string())
        .status()
        .unwrap();
    assert!(status.success(), "could not kill {pid}");
}

/// (a) the process is gone, (b) the tunnel is `Stopped`, (c) the registry is
/// clean — after a stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_a_tunnel_kills_the_process_and_clears_the_registry() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, _log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", false);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();

    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(tunnel.state, TunnelState::Running);
    let pid = tunnel.pid.expect("a running tunnel has a pid");
    assert!(process_is_alive(pid), "the fake ssh is running");
    // Let the script come up — it is the process the engine tracks, but it
    // needs a moment to actually run.
    wait_for_start_count(&_log, 1, Duration::from_secs(10)).await;

    // The registry knows about the process.
    let registry = read_registry(dir.path());
    assert_eq!(registry.len(), 1, "the registry has the pid: {registry:?}");
    assert_eq!(registry[0]["pid"].as_i64(), Some(pid as i64));

    engine.tunnel_service.stop(profile_id).await.unwrap();

    // (a) The ssh process is gone.
    assert!(!process_is_alive(pid), "the ssh process is gone");
    // (b) The tunnel reached `Stopped` — not `Stopping` forever.
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(tunnel.state, TunnelState::Stopped);
    assert!(tunnel.pid.is_none(), "a stopped tunnel has no pid");
    assert!(tunnel.stopped_at.is_some(), "a stopped tunnel has a stopped_at");
    // (c) The PID registry is clean.
    assert!(
        read_registry(dir.path()).is_empty(),
        "the registry is cleaned: {:?}",
        read_registry(dir.path())
    );

    std::env::remove_var("JANUS_SSH_BIN");
}

/// (d) A dying ssh process fails the tunnel — and brings it back, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dying_ssh_process_fails_the_tunnel_and_reconnects_once() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", true);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    let first_pid = tunnel.pid.expect("a running tunnel has a pid");
    assert_eq!(
        wait_for_start_count(&log, 1, Duration::from_secs(10)).await,
        1,
        "the fake ssh started once"
    );

    // The ssh process dies on its own.
    kill(first_pid);

    // The tunnel says so — and says why.
    let failed = wait_for_state(&engine, profile_id, Duration::from_secs(5), |t| {
        t.state == TunnelState::Error
    })
    .await
    .expect("the tunnel failed");
    assert!(
        failed.last_error.is_some(),
        "the failure is recorded: {failed:?}"
    );
    assert!(failed.pid.is_none(), "a failed tunnel has no pid");

    // ... and it comes back: a **new** process, with a new pid.
    let back = wait_for_state(&engine, profile_id, Duration::from_secs(15), |t| {
        t.state == TunnelState::Running && t.pid.is_some() && t.pid != Some(first_pid)
    })
    .await
    .expect("the tunnel was brought back");
    let second_pid = back.pid.unwrap();
    assert_ne!(second_pid, first_pid, "a new ssh process");
    assert!(process_is_alive(second_pid), "the new ssh process is running");

    // Exactly **one** reconnect: the fake ssh was started twice, not three
    // times, and the registry knows about the new process only.
    assert_eq!(
        wait_for_start_count(&log, 2, Duration::from_secs(10)).await,
        2,
        "exactly one reconnect"
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(start_count(&log), 2, "still exactly one reconnect");
    let registry = read_registry(dir.path());
    assert_eq!(registry.len(), 1, "one live process in the registry: {registry:?}");
    assert_eq!(registry[0]["pid"].as_i64(), Some(second_pid as i64));

    // Leave nothing behind.
    engine.tunnel_service.stop(profile_id).await.unwrap();
    std::env::remove_var("JANUS_SSH_BIN");
}

/// A tunnel that dies is not brought back when the profile says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dying_ssh_process_is_not_brought_back_without_auto_reconnect() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", false);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    let pid = tunnel.pid.unwrap();
    // Let the script come up before it is killed.
    wait_for_start_count(&log, 1, Duration::from_secs(10)).await;

    kill(pid);

    let failed = wait_for_state(&engine, profile_id, Duration::from_secs(5), |t| {
        t.state == TunnelState::Error
    })
    .await
    .expect("the tunnel failed");

    // No reconnect — the profile does not want one.
    wait_for_start_count(&log, 1, Duration::from_secs(10)).await;
    tokio::time::sleep(Duration::from_millis(2000)).await;
    let still = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(still.state, TunnelState::Error);
    assert_eq!(still.pid, failed.pid);
    assert_eq!(start_count(&log), 1, "the fake ssh was not started again");

    std::env::remove_var("JANUS_SSH_BIN");
}

/// The profile is loaded from disk, so the engine's in-memory state agrees
/// with the file it was given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_engine_loads_the_profile_it_was_built_with() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, _log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", false);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    let profile = engine
        .profile_service
        .read()
        .await
        .get(&profile_id)
        .await
        .expect("the profile is loaded");
    assert_eq!(profile.name, "demo");
    assert_eq!(profile.forwards.len(), 1);

    std::env::remove_var("JANUS_SSH_BIN");
}
