//! The tunnel lifecycle, exercised against a **fake ssh**.
//!
//! `JANUS_SSH_BIN` points the engine at something that stands in for
//! ssh. For a tunnel that is supposed to stay up it is a script that
//! writes a line to a log (so the test can count how many processes were
//! started) and then sleeps. For a tunnel that is supposed to **die at
//! once** it is `/usr/bin/false` — a binary, because a shell script has
//! to be interpreted before it does anything, and that start-up (about
//! 0.6s here, and not the same from one attempt to the next) would be
//! charged to the very attempts these tests measure. Nothing leaves the
//! machine either way.
//!
//! What is verified here is the part the engine got wrong for a long time:
//!
//! - a stopped tunnel really kills its ssh process,
//! - the tunnel reaches `Stopped` — not `Stopping` forever,
//! - the PID registry is cleaned up,
//! - a tunnel whose ssh process dies on its own is reported as failed
//!   **and brought back** — exactly once,
//! - and a tunnel whose ssh process dies **at once** is not brought back
//!   once a second, forever: the backoff has to grow.
//!
//! `JANUS_SSH_BIN` is a **process-wide** environment variable, so the tests
//! in this file cannot run in parallel. Every test takes the lock first.

#![cfg(unix)]

use janus_ssh_lib::domain::{Tunnel, TunnelState};
use janus_ssh_lib::engine;
use janus_ssh_lib::error::AppError;
use janus_ssh_lib::persistence::atomic_json_store::AtomicJsonStore;
use janus_ssh_lib::persistence::managed_pid_dao::{JsonManagedPIDDAO, ManagedPIDDAO};
use janus_ssh_lib::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use janus_ssh_lib::persistence::project_dao::{JsonProjectDAO, ProjectDAO};
use janus_ssh_lib::persistence::settings_dao::{JsonSettingsDAO, SettingsDAO};
use janus_ssh_lib::posix::process_is_alive;
use janus_ssh_lib::services::services_container::ServicesContainer;
use janus_ssh_lib::ssh::ssh_command_builder::SshCommand;
use janus_ssh_lib::ssh::ssh_process_manager::{SshProcessHandle, SshProcessManaging};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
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

/// A fake ssh that dies at once — `/usr/bin/false`.
///
/// It ignores every argument and exits with 1: the verdict a broken ssh
/// gives, and it gives it in about a millisecond.
///
/// **A binary, not a shell script.** The script's cost is not the
/// `exit 1` — it is the **interpreter's start-up**. On this machine
/// `/bin/sh` needs ~0.6s (300 runs: p50 622ms, p99 992ms, max
/// 1041ms), and that time is charged to the attempt the test is trying
/// to measure. What made it worse: the start-up is not constant — it
/// ranges over 0.4s from one run to the next — and that spread landed
/// **in the gaps** between the attempts. The first retry's gap could
/// come out 40% shorter than the backoff really was, and the
/// assertion failed. `/usr/bin/false` starts in ~1.5ms (max 10ms over
/// the same 300 runs).
fn fake_ssh_that_dies_at_once() -> PathBuf {
    let path = PathBuf::from("/usr/bin/false");
    assert!(
        path.exists(),
        "the fake ssh must be there: {}",
        path.display()
    );
    path
}

/// A fake ssh that dies at once: it logs that it started and exits.
///
/// This is the ssh of a server that is **down** — the case the
/// auto-reconnect has to survive without turning into a busy loop.
///
/// **Only the daemon test uses it.** It is a shell script, and the
/// interpreter's start-up is charged to every attempt — the daemon
/// lives in another thread, so a log file is the only channel the
/// test can watch. The assertions there are about the **count** of the
/// attempts, which a slow start-up does not distort: the count only
/// has to arrive within a window of seconds. The tests that measure
/// the **gaps** between the attempts use [`fake_ssh_that_dies_at_once`]
/// and watch the engine's own timestamps instead.
fn fake_ssh_that_dies_and_logs(dir: &Path) -> (PathBuf, PathBuf) {
    let script = dir.join("fake-ssh-dies");
    let log = dir.join("fake-ssh-dies.log");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho started >> \"{}\"\nexit 1\n", log.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, log)
}

/// The attempts the engine made — and when.
///
/// The engine writes `started_at` into the tunnel every time it
/// launches the ssh process: the first attempt and every retry. The
/// value is the moment the launch happened, so the test measures the
/// **engine's** backoff — not how long the fake ssh took to come up.
///
/// **Why not the fake ssh's own log.** A shell script has to be
/// *interpreted* before it writes its first line, and that start-up
/// (about 0.6s here, and not the same from one attempt to the next)
/// was charged to the attempt — straight into the gaps the backoff
/// tests measure. The fake ssh is a binary now, and the timestamps
/// below are the engine's own.
struct Attempts {
    times: Arc<Mutex<Vec<chrono::DateTime<chrono::Utc>>>>,
}

impl Attempts {
    /// Watch the attempts of a tunnel.
    ///
    /// The watcher has to run for the whole test: the tunnel holds
    /// only the **last** `started_at`, so an attempt that goes by
    /// while the watcher is asleep is gone for good. The poll is
    /// frequent — the attempts are at least 200ms apart — so an
    /// attempt is not missed.
    fn watch(engine: &ServicesContainer, profile_id: Uuid) -> Attempts {
        let service = engine.tunnel_service.clone();
        let times = Arc::new(Mutex::new(Vec::new()));
        tokio::spawn({
            let times = times.clone();
            async move {
                loop {
                    if let Some(tunnel) = service.get(&profile_id).await {
                        if let Some(started_at) = tunnel.started_at {
                            let mut times = times.lock().unwrap();
                            if times.last() != Some(&started_at) {
                                times.push(started_at);
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            }
        });
        Attempts { times }
    }

    /// The attempts so far — the moment each one was launched.
    fn times(&self) -> Vec<chrono::DateTime<chrono::Utc>> {
        self.times.lock().unwrap().clone()
    }

    /// How many attempts have been made.
    fn count(&self) -> usize {
        self.times.lock().unwrap().len()
    }
}

/// Wait until the watcher has seen `n` attempts.
///
/// The attempts it has seen are returned — the moment each one was
/// launched. The wait is bounded: a timeout gives back what there is,
/// and the caller decides what that means.
async fn wait_for_attempts(
    attempts: &Attempts,
    n: usize,
    timeout: Duration,
) -> Vec<chrono::DateTime<chrono::Utc>> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let times = attempts.times();
        if times.len() >= n || std::time::Instant::now() >= deadline {
            return times;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// The gaps between the attempts — how long the backoff waited.
fn gaps_between(times: &[chrono::DateTime<chrono::Utc>]) -> Vec<Duration> {
    times
        .windows(2)
        .map(|w| (w[1] - w[0]).to_std().unwrap_or_default())
        .collect()
}

/// Write the settings — with the backoff policy the test needs.
///
/// The policy is the user's: the engine reads it out of the settings, so
/// a configured `max_attempts` is the limit that is actually applied.
fn write_settings(dir: &Path, policy: Value) {
    let settings = serde_json::json!({
        "version": 1,
        "general": {
            "launch_at_login": false,
            "show_menu_bar_icon": true,
            "quit_on_window_close": false,
            "theme": "System",
        },
        "ssh": { "config_path": "~/.ssh/config", "resolve_includes": true },
        "tunnel": {
            "default_auto_reconnect": true,
            "default_port_conflict_check": true,
            "exit_on_forward_failure": true,
            "backoff_policy": policy,
        }
    });
    std::fs::write(
        dir.join("settings.json"),
        serde_json::to_string_pretty(&settings).unwrap(),
    )
    .unwrap();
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

/// Write **two** profiles — for the case where more than one tunnel has
/// to be reported.
fn write_two_profiles(dir: &Path) -> (Uuid, Uuid) {
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let now = chrono::Utc::now().to_rfc3339();
    let one = |id: Uuid, name: &str, local_port: u16| {
        serde_json::json!({
            "id": id.to_string(),
            "name": name,
            "ssh_host_alias": "localhost",
            "forwards": [{
                "id": Uuid::new_v4().to_string(),
                "local_host": "127.0.0.1",
                "local_port": local_port,
                "remote_host": "127.0.0.1",
                "remote_port": 80,
                "label": Value::Null,
            }],
            "behavior": {
                "enabled": true,
                "auto_reconnect": false,
                "auto_start": false,
            },
            "created_at": now,
            "updated_at": now,
        })
    };
    let envelope = serde_json::json!({
        "version": 1,
        "profiles": [one(first, "one", 18080), one(second, "two", 18081)],
    });
    std::fs::write(
        dir.join("profiles.json"),
        serde_json::to_string_pretty(&envelope).unwrap(),
    )
    .unwrap();
    (first, second)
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
    assert_eq!(
        wait_for_start_count(&_log, 1, Duration::from_secs(10)).await,
        1,
        "the fake ssh really started"
    );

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
    //
    // The state is `Reconnecting`, not `Error`: the retry is on its way,
    // and a tunnel that is waiting for it is **alive** — the daemon's
    // idle watchdog must not walk away from it.
    let failed = wait_for_state(&engine, profile_id, Duration::from_secs(5), |t| {
        t.state == TunnelState::Reconnecting
    })
    .await
    .expect("the tunnel is reconnecting");
    assert!(
        failed.last_error.is_some(),
        "the failure is recorded: {failed:?}"
    );
    // The message says **exactly** what happened: the process was killed
    // by signal 9, so there is no exit code.
    assert_eq!(
        failed.last_error.as_deref(),
        Some("ssh exited: code=None signal=Some(9)"),
        "the failure says what happened: {failed:?}"
    );
    assert!(failed.pid.is_none(), "a down tunnel has no pid");
    assert!(
        janus_ssh_lib::cli::tunnel_is_running(&failed),
        "a tunnel that is waiting for its retry is alive: {failed:?}"
    );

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

/// A ssh that dies at once must not be retried once a second, forever.
///
/// The auto-reconnect is **unbounded** — the default policy has no attempt
/// limit, because a tunnel that is supposed to stay up has to come back
/// however long the server is down. The backoff is therefore the only
/// thing that keeps a server that is down from being hammered: the gaps
/// between the attempts have to **grow** (1s → 2s → 4s → …), and the
/// number of attempts in a fixed window has to stay small.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ssh_that_dies_immediately_is_not_retried_once_a_second() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_SSH_BIN", fake_ssh_that_dies_at_once());

    // The **default** policy: 1s, ×2, a 30s ceiling, no attempt limit.
    let profile_id = write_profile(dir.path(), "doomed", true);
    let engine = engine::bootstrap(dir.path()).await.unwrap();
    let attempts = Attempts::watch(&engine, profile_id);

    engine.tunnel_service.start(profile_id).await.unwrap();

    // Twelve seconds of watching. With a backoff that grows the attempts
    // land at 0s, 1s, 3s and 7s — four of them. A backoff that never grew
    // would attempt **every** second: thirteen.
    let times = wait_for_attempts(&attempts, 6, Duration::from_secs(12)).await;
    assert!(
        times.len() <= 5,
        "the attempts converge instead of running at 1 Hz: {times:?}"
    );
    // **Four** attempts, not three: the gap assertions below look at the
    // third gap, and a test that indexes past the end of its own vector
    // dies with an index panic instead of a readable failure.
    assert!(
        times.len() >= 4,
        "the tunnel really was brought back: {times:?}"
    );

    // The gaps grow: the backoff escalates.
    //
    // The gaps are the **engine's own** — the moment it launched each
    // attempt. They are not the moment a shell script got round to
    // writing its log line: that start-up is neither fast nor the same
    // from one attempt to the next, and it landed straight in these
    // numbers.
    let gaps = gaps_between(&times);
    assert!(gaps.len() >= 3, "enough gaps to look at: {gaps:?}");
    assert!(gaps[0] >= Duration::from_millis(900), "the first retry waits a second: {gaps:?}");
    assert!(gaps[1] >= Duration::from_millis(1800), "the second retry waits two: {gaps:?}");
    assert!(gaps[2] >= Duration::from_millis(3500), "the third retry waits four: {gaps:?}");

    // The user stops it: nothing may come back.
    engine.tunnel_service.stop(profile_id).await.unwrap();
    // An attempt that was already on its way when the stop landed is
    // still an attempt — let the watcher see it before the count is
    // taken.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let after_stop = attempts.count();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        attempts.count(),
        after_stop,
        "a stopped tunnel stays stopped"
    );

    std::env::remove_var("JANUS_SSH_BIN");
}

/// The backoff really escalates — with a policy small enough to watch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_backoff_grows_with_every_failed_attempt() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_SSH_BIN", fake_ssh_that_dies_at_once());
    // 200ms, ×2 — the same shape as the default policy, small enough to
    // watch the whole ladder.
    write_settings(
        dir.path(),
        serde_json::json!({
            "initial_delay_ms": 200,
            "multiplier": 2.0,
            "max_delay_ms": 5000,
            "max_attempts": null,
        }),
    );

    let profile_id = write_profile(dir.path(), "doomed", true);
    let engine = engine::bootstrap(dir.path()).await.unwrap();
    let attempts = Attempts::watch(&engine, profile_id);

    engine.tunnel_service.start(profile_id).await.unwrap();

    let times = wait_for_attempts(&attempts, 5, Duration::from_secs(12)).await;
    // **Five** attempts, not four: the assertions below look at the
    // fourth gap, and a test that indexes past the end of its own
    // vector dies with an index panic instead of a readable failure.
    assert!(times.len() >= 5, "enough attempts to see the ladder: {times:?}");
    let gaps = gaps_between(&times);
    assert!(gaps[0] >= Duration::from_millis(150), "200ms: {gaps:?}");
    assert!(gaps[1] >= Duration::from_millis(300), "400ms: {gaps:?}");
    assert!(gaps[2] >= Duration::from_millis(600), "800ms: {gaps:?}");
    assert!(gaps[3] >= Duration::from_millis(1200), "1600ms: {gaps:?}");

    engine.tunnel_service.stop(profile_id).await.unwrap();
    std::env::remove_var("JANUS_SSH_BIN");
}

/// The attempt limit the user configured is the limit that applies.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reconnect_gives_up_after_the_configured_number_of_attempts() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_SSH_BIN", fake_ssh_that_dies_at_once());
    // 300ms, ×2, three attempts and then no more. The delay is a
    // **test parameter**: what matters is the number of attempts, and a
    // delay that is long enough leaves the watcher room to see every
    // one of them.
    write_settings(
        dir.path(),
        serde_json::json!({
            "initial_delay_ms": 300,
            "multiplier": 2.0,
            "max_delay_ms": 1000,
            "max_attempts": 3,
        }),
    );

    let profile_id = write_profile(dir.path(), "doomed", true);
    let engine = engine::bootstrap(dir.path()).await.unwrap();
    let attempts = Attempts::watch(&engine, profile_id);

    engine.tunnel_service.start(profile_id).await.unwrap();

    // The start itself plus three retries — and then it gives up.
    let times = wait_for_attempts(&attempts, 4, Duration::from_secs(12)).await;
    assert_eq!(times.len(), 4, "one start and three retries: {times:?}");

    // And nothing comes along afterwards.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(attempts.count(), 4, "the retries stopped: {times:?}");

    // The tunnel says what happened.
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(tunnel.state, TunnelState::Error);
    assert!(tunnel.last_error.is_some());

    std::env::remove_var("JANUS_SSH_BIN");
}

/// A stop that lands while the reconnect is waiting is not undone by it.
///
/// The reconnect is in flight — the ssh process died and the retry is
/// scheduled. The user stops the tunnel in the meantime: the retry must
/// not resurrect it, and the CLI must not say "stopped" while the tunnel
/// is up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_during_the_reconnect_backoff_keeps_the_tunnel_stopped() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_SSH_BIN", fake_ssh_that_dies_at_once());
    // A long first delay: the stop is guaranteed to land while the
    // reconnect is waiting.
    write_settings(
        dir.path(),
        serde_json::json!({
            "initial_delay_ms": 3000,
            "multiplier": 2.0,
            "max_delay_ms": 30000,
            "max_attempts": null,
        }),
    );

    let profile_id = write_profile(dir.path(), "doomed", true);
    let engine = engine::bootstrap(dir.path()).await.unwrap();
    let attempts = Attempts::watch(&engine, profile_id);

    engine.tunnel_service.start(profile_id).await.unwrap();
    assert_eq!(
        wait_for_attempts(&attempts, 1, Duration::from_secs(10)).await.len(),
        1,
        "the fake ssh started once"
    );

    // The ssh died; the retry is waiting. The user stops the tunnel.
    engine.tunnel_service.stop(profile_id).await.unwrap();
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(tunnel.state, TunnelState::Stopped);

    // Well past the delay the retry was going to wait.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(attempts.count(), 1, "the retry did not happen");
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(tunnel.state, TunnelState::Stopped, "the tunnel stayed stopped");
    assert!(
        !janus_ssh_lib::cli::tunnel_is_running(&tunnel),
        "a stopped tunnel is not running: {tunnel:?}"
    );

    std::env::remove_var("JANUS_SSH_BIN");
}

/// `stop_all` keeps the diagnostics of the tunnels that are already down.
///
/// The history the user wants to see — why a tunnel failed, when it
/// stopped — has to survive a "stop everything".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_all_keeps_the_diagnostics_of_a_tunnel_that_is_already_down() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", false);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();
    let pid = engine
        .tunnel_service
        .get(&profile_id)
        .await
        .unwrap()
        .pid
        .expect("a running tunnel has a pid");
    assert_eq!(
        wait_for_start_count(&log, 1, Duration::from_secs(10)).await,
        1,
        "the fake ssh started once"
    );

    // The ssh dies on its own: the tunnel is down, with the reason.
    kill(pid);
    let failed = wait_for_state(&engine, profile_id, Duration::from_secs(5), |t| {
        t.state == TunnelState::Error
    })
    .await
    .expect("the tunnel failed");
    let error = failed.last_error.clone().expect("the failure is recorded");

    // "Stop everything" — the tunnel that is already down keeps its
    // history.
    engine.tunnel_service.stop_all().await.unwrap();

    let after = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(after.state, TunnelState::Error, "the diagnostics survive");
    assert_eq!(
        after.last_error.as_deref(),
        Some(error.as_str()),
        "the reason is kept"
    );
    assert_eq!(
        after.stopped_at, failed.stopped_at,
        "the timestamp is kept"
    );

    std::env::remove_var("JANUS_SSH_BIN");
}

/// The tunnels go with the app.
///
/// The ssh processes are the engine's children: an ssh that outlives the
/// app keeps the local ports the tunnels were given, and it looks like a
/// tunnel nobody owns — the next engine finds it as an orphan, but the
/// port is taken until then.
///
/// This is the routine the GUI's exit path calls
/// ([`engine::stop_every_tunnel`]); the daemon's exit path calls it too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tunnels_are_stopped_when_the_engine_goes_away() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", false);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();
    let pid = engine
        .tunnel_service
        .get(&profile_id)
        .await
        .unwrap()
        .pid
        .expect("a running tunnel has a pid");
    assert_eq!(
        wait_for_start_count(&log, 1, Duration::from_secs(10)).await,
        1,
        "the fake ssh started once"
    );
    assert!(process_is_alive(pid), "the ssh process is running");

    // The app is going away.
    let stopped = engine::stop_every_tunnel(&engine).await.expect("the tunnels stop");

    assert_eq!(stopped, 1, "one tunnel was stopped");
    // **The ssh process did not outlive the app.**
    assert!(!process_is_alive(pid), "the ssh process is gone");
    // The tunnel says so.
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(tunnel.state, TunnelState::Stopped, "{tunnel:?}");
    // And the PID registry is clean — the next engine has nothing to
    // sweep.
    assert!(
        read_registry(dir.path()).is_empty(),
        "the registry is cleaned: {:?}",
        read_registry(dir.path())
    );

    std::env::remove_var("JANUS_SSH_BIN");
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

/// An engine whose ssh process refuses to die.
///
/// The stop cannot be carried out — and it says so. The tunnel must not
/// be left in `Stopping`: that state counts as "running", so the CLI's
/// "already running" guard and the daemon's idle watchdog would take a
/// stuck tunnel for a live one, and the tunnel could never be started
/// again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_that_cannot_be_stopped_is_left_in_error_and_says_which_one() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, _log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", false);

    // The same engine, with a process that never reports its exit.
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let settings_dao: Arc<dyn SettingsDAO> = Arc::new(JsonSettingsDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store.clone()));
    let managed_pid_dao: Arc<dyn ManagedPIDDAO> = Arc::new(JsonManagedPIDDAO::new(store.clone()));
    let engine = ServicesContainer::bootstrap(
        profile_dao,
        settings_dao,
        managed_pid_dao,
        project_dao,
        Arc::new(SilentSshManager),
    )
    .await
    .unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(tunnel.state, TunnelState::Running);

    // The stop cannot be carried out — and it says which tunnel it was.
    let err = engine
        .tunnel_service
        .stop(profile_id)
        .await
        .expect_err("the stop times out");
    match &err {
        AppError::TunnelStopTimeout { profile_ids, .. } => {
            assert!(
                profile_ids.contains(&profile_id.to_string()),
                "the error names the tunnel: {err:?}"
            );
        }
        other => panic!("expected a stop timeout, got {other:?}"),
    }

    // The tunnel is in `Error` — not in `Stopping`.
    let tunnel = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(tunnel.state, TunnelState::Error, "the tunnel is not stuck");
    assert!(
        !janus_ssh_lib::cli::tunnel_is_running(&tunnel),
        "a stuck tunnel must not count as running: {tunnel:?}"
    );

    std::env::remove_var("JANUS_SSH_BIN");
}

/// `stop_all` names **every** tunnel that refused to stop.
///
/// One stuck tunnel is not enough: the error has to carry the ids of
/// **all** of them, or the user does not know which ones are still
/// running (spec §7.2). The CLI only renders the message — that the
/// engine really collects every id is what is tested here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_all_names_every_tunnel_that_refused_to_stop() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, _log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let (first, second) = write_two_profiles(dir.path());

    // The same engine, with a process that never reports its exit.
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let settings_dao: Arc<dyn SettingsDAO> = Arc::new(JsonSettingsDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store.clone()));
    let managed_pid_dao: Arc<dyn ManagedPIDDAO> = Arc::new(JsonManagedPIDDAO::new(store.clone()));
    let engine = ServicesContainer::bootstrap(
        profile_dao,
        settings_dao,
        managed_pid_dao,
        project_dao,
        Arc::new(SilentSshManager),
    )
    .await
    .unwrap();

    engine.tunnel_service.start(first).await.unwrap();
    engine.tunnel_service.start(second).await.unwrap();

    // Both of them refuse to stop — and **both** are named.
    let err = engine
        .tunnel_service
        .stop_all()
        .await
        .expect_err("the stop times out");
    match &err {
        AppError::TunnelStopTimeout { profile_ids, .. } => {
            assert!(
                profile_ids.contains(&first.to_string()),
                "the error names the first tunnel: {err:?}"
            );
            assert!(
                profile_ids.contains(&second.to_string()),
                "the error names the second tunnel: {err:?}"
            );
        }
        other => panic!("expected a stop timeout, got {other:?}"),
    }

    std::env::remove_var("JANUS_SSH_BIN");
}

/// A tunnel that is waiting for its retry says so — and it is **alive**.
///
/// The state is what the daemon's idle watchdog and the CLI's "is it
/// running?" check look at. A tunnel that says `Error` while its retry
/// is waiting looks idle: the daemon walks away from it, and the retry
/// dies with it. `Reconnecting` is what keeps both honest.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_that_is_waiting_for_its_retry_says_reconnecting() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_SSH_BIN", fake_ssh_that_dies_at_once());
    // A long first delay: the tunnel stays in the backoff window while
    // the test looks at it.
    write_settings(
        dir.path(),
        serde_json::json!({
            "initial_delay_ms": 3000,
            "multiplier": 2.0,
            "max_delay_ms": 30000,
            "max_attempts": null,
        }),
    );

    let profile_id = write_profile(dir.path(), "doomed", true);
    let engine = engine::bootstrap(dir.path()).await.unwrap();
    let attempts = Attempts::watch(&engine, profile_id);

    engine.tunnel_service.start(profile_id).await.unwrap();
    assert_eq!(
        wait_for_attempts(&attempts, 1, Duration::from_secs(10)).await.len(),
        1,
        "the fake ssh started once"
    );

    // The process died — the tunnel is waiting for the next attempt.
    let waiting = wait_for_state(&engine, profile_id, Duration::from_secs(5), |t| {
        t.state == TunnelState::Reconnecting
    })
    .await
    .expect("the tunnel is reconnecting");
    assert!(
        waiting.last_error.is_some(),
        "the reason it went down is kept: {waiting:?}"
    );
    assert!(
        janus_ssh_lib::cli::tunnel_is_running(&waiting),
        "a tunnel that is waiting for its retry counts as running: {waiting:?}"
    );

    // And the user can stop it — the pending retry is cancelled.
    engine.tunnel_service.stop(profile_id).await.unwrap();
    let stopped = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(stopped.state, TunnelState::Stopped, "the tunnel was stopped");
    assert!(
        !janus_ssh_lib::cli::tunnel_is_running(&stopped),
        "a stopped tunnel is not running: {stopped:?}"
    );
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(attempts.count(), 1, "the retry did not happen");

    std::env::remove_var("JANUS_SSH_BIN");
}

/// Disable a profile — the user turns the tunnel off in the GUI.
async fn disable_profile(
    engine: &janus_ssh_lib::services::services_container::ServicesContainer,
    profile_id: Uuid,
) {
    let profile = {
        let mut profile = engine
            .profile_service
            .read()
            .await
            .get(&profile_id)
            .await
            .expect("the profile is loaded");
        profile.behavior.enabled = false;
        profile
    };
    engine
        .profile_service
        .write()
        .await
        .update(profile)
        .await
        .expect("the profile is saved");
}

/// A retry that wakes up after the tunnel was restarted must not close
/// the live tunnel out.
///
/// The sequence, step by step:
///
/// 1. the ssh process dies — the tunnel is `Reconnecting` and a retry is
///    armed,
/// 2. the user starts the tunnel again (the GUI/API path) — a new ssh
///    process, a new generation, the state `Running`,
/// 3. the user disables the profile,
/// 4. the armed retry wakes up — the profile is disabled, so the retry
///    chain is over and the tunnel has to be closed out.
///
/// Step 4 must **not** write `Error` over the tunnel that step 2
/// brought up. The ssh process is alive and forwarding ports, and a
/// tunnel that says `Error` looks idle to the daemon's idle watchdog —
/// which would then shut the daemon down and take the ssh process with
/// it. That is the "the tunnel dies silently" bug, in a new coat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_that_wakes_up_after_a_restart_does_not_close_the_live_tunnel() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);
    // A long enough first delay: the restart and the profile change have
    // to land while the retry is waiting.
    write_settings(
        dir.path(),
        serde_json::json!({
            "initial_delay_ms": 3000,
            "multiplier": 2.0,
            "max_delay_ms": 30000,
            "max_attempts": null,
        }),
    );

    let profile_id = write_profile(dir.path(), "demo", true);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();
    let first = engine.tunnel_service.get(&profile_id).await.unwrap();
    let first_pid = first.pid.expect("a running tunnel has a pid");
    assert_eq!(
        wait_for_start_count(&log, 1, Duration::from_secs(10)).await,
        1,
        "the fake ssh started once"
    );

    // (1) The ssh process dies: the tunnel waits for its retry.
    kill(first_pid);
    wait_for_state(&engine, profile_id, Duration::from_secs(5), |t| {
        t.state == TunnelState::Reconnecting
    })
    .await
    .expect("the tunnel is reconnecting");

    // (2) The user starts the tunnel again.
    engine.tunnel_service.start(profile_id).await.unwrap();
    let restarted = wait_for_state(&engine, profile_id, Duration::from_secs(5), |t| {
        t.state == TunnelState::Running && t.pid.is_some()
    })
    .await
    .expect("the tunnel is running again");
    let second_pid = restarted.pid.unwrap();
    assert_ne!(second_pid, first_pid, "a new ssh process");
    assert_eq!(
        wait_for_start_count(&log, 2, Duration::from_secs(10)).await,
        2,
        "the tunnel was started again"
    );

    // (3) The user disables the profile.
    disable_profile(&engine, profile_id).await;

    // (4) The armed retry wakes up — well past its three-second delay.
    tokio::time::sleep(Duration::from_secs(5)).await;

    // The live tunnel is untouched.
    let after = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(
        after.state, TunnelState::Running,
        "the live tunnel was closed out: {after:?}"
    );
    assert_eq!(
        after.pid,
        Some(second_pid),
        "the live tunnel kept its pid: {after:?}"
    );
    assert!(
        after.last_error.is_none(),
        "the live tunnel has no error: {after:?}"
    );
    assert!(
        process_is_alive(second_pid),
        "the ssh process is still running"
    );
    assert!(
        janus_ssh_lib::cli::tunnel_is_running(&after),
        "the tunnel counts as running: {after:?}"
    );
    assert_eq!(
        start_count(&log),
        2,
        "the stale retry did not start a third ssh process"
    );

    engine.tunnel_service.stop(profile_id).await.unwrap();
    std::env::remove_var("JANUS_SSH_BIN");
}

/// A tunnel that is waiting for its retry **and** whose profile is turned
/// off is closed out.
///
/// The counterpart of the test above: the terminal state has to be
/// written when the retry really is the last one — otherwise the tunnel
/// would promise a retry that is not on its way, and the daemon's idle
/// watchdog would keep a daemon alive for a tunnel that is never coming
/// back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_whose_profile_is_disabled_while_it_waits_is_closed_out() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);
    // A delay long enough for the profile change to land while the retry
    // is waiting.
    write_settings(
        dir.path(),
        serde_json::json!({
            "initial_delay_ms": 2000,
            "multiplier": 2.0,
            "max_delay_ms": 30000,
            "max_attempts": null,
        }),
    );

    let profile_id = write_profile(dir.path(), "demo", true);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();
    let pid = engine
        .tunnel_service
        .get(&profile_id)
        .await
        .unwrap()
        .pid
        .expect("a running tunnel has a pid");
    assert_eq!(
        wait_for_start_count(&log, 1, Duration::from_secs(10)).await,
        1,
        "the fake ssh started once"
    );

    // The ssh process dies: the tunnel waits for its retry.
    kill(pid);
    wait_for_state(&engine, profile_id, Duration::from_secs(5), |t| {
        t.state == TunnelState::Reconnecting
    })
    .await
    .expect("the tunnel is reconnecting");

    // The user turns the profile off — the retry chain is over.
    disable_profile(&engine, profile_id).await;

    let closed = wait_for_state(&engine, profile_id, Duration::from_secs(15), |t| {
        t.state == TunnelState::Error
    })
    .await
    .expect("the tunnel was closed out");
    assert_eq!(
        closed.last_error.as_deref(),
        Some("the profile is disabled"),
        "the reason says why: {closed:?}"
    );
    assert!(closed.pid.is_none(), "a closed out tunnel has no pid: {closed:?}");

    std::env::remove_var("JANUS_SSH_BIN");
}

/// A tunnel that is up is not started again.
///
/// The second ssh process would orphan the first one: the launch bumps
/// the generation, the first observation task drops every event of the
/// live process from then on — and the process keeps running with
/// nobody watching it (spec §7.2, risk R8). The CLI has this guard; the
/// GUI/API path did not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn starting_a_running_tunnel_is_refused() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", false);
    let engine = engine::bootstrap(dir.path()).await.unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();
    let first = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(first.state, TunnelState::Running);
    let first_pid = first.pid.expect("a running tunnel has a pid");
    assert_eq!(
        wait_for_start_count(&log, 1, Duration::from_secs(10)).await,
        1,
        "the fake ssh started once"
    );

    // The second start is refused — and says which tunnel it is.
    let err = engine
        .tunnel_service
        .start(profile_id)
        .await
        .expect_err("the second start is refused");
    match &err {
        AppError::ProfileAlreadyRunning { name, pid } => {
            assert_eq!(name, "demo", "the error names the profile: {err:?}");
            assert_eq!(*pid, first_pid, "the error names the process: {err:?}");
        }
        other => panic!("expected \"already running\", got {other:?}"),
    }

    // The tunnel is untouched, and there is no second ssh process.
    let after = engine.tunnel_service.get(&profile_id).await.unwrap();
    assert_eq!(after.state, TunnelState::Running);
    assert_eq!(after.pid, Some(first_pid));
    assert!(process_is_alive(first_pid), "the ssh process is still running");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(start_count(&log), 1, "no second ssh process was started");

    engine.tunnel_service.stop(profile_id).await.unwrap();
    std::env::remove_var("JANUS_SSH_BIN");
}

/// The daemon's idle watchdog must not cut the auto-reconnect short.
///
/// The daemon exits when nothing is running for `idle_timeout` seconds.
/// A tunnel that is **reconnecting** is not idle — its retry is on its
/// way. Without that, the daemon quits while the tunnel is waiting and
/// takes the pending retry with it: "auto-reconnect" would mean "five
/// retries and then silence", and `tunnel status` would answer "no
/// tunnels running".
///
/// **The idle timeout is 15 seconds, not the default 60.** What is
/// tested here is the invariant — *the watchdog must not fire while a
/// tunnel has a pending retry* — and not the value of the default. The
/// same code path is walked with a shorter timeout: without the fix the
/// daemon dies at 15 seconds and the assertion fails in exactly the same
/// readable way, and the test is four times cheaper.
///
/// The observation window is 40 seconds — well past the timeout, and long
/// enough for the backoff ladder to be climbed a few times.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_daemon_outlives_the_backoff_of_a_tunnel_that_keeps_dying() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh_that_dies_and_logs(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let profile_id = write_profile(dir.path(), "doomed", true);

    // The **real daemon** — the very code the `serve` subcommand runs.
    let daemon = std::thread::spawn(|| janus_ssh_lib::cli::daemon::serve(15));

    // Wait for it to register itself.
    let mut link = wait_for_engine(Duration::from_secs(10)).await;

    // Start the tunnel.
    link.call(
        janus_ssh_lib::ipc::method::START_TUNNEL,
        serde_json::json!({ "profile_id": profile_id.to_string() }),
    )
    .await
    .expect("the tunnel starts");

    // The retry works at all: the ssh process dies at once and the
    // tunnel comes back.
    assert!(
        wait_for_start_count(&log, 2, Duration::from_secs(10)).await >= 2,
        "the tunnel was retried"
    );

    // ... and 40 seconds later — well past the idle timeout — the daemon
    // is still there.
    tokio::time::sleep(Duration::from_secs(40)).await;

    // **Everything the assertions need is collected before the shutdown.**
    // A failing assertion must not leave a live daemon behind: it would
    // hold on to the endpoint file in the temporary directory, and the
    // next test in this binary could pick that stale engine up — and
    // fail for a reason that has nothing to do with itself.
    let alive = janus_ssh_lib::cli::engine_link::EngineLink::open_existing().await;
    let attempts = start_count(&log);

    // Clean up: the daemon stops its tunnels and goes away.
    let _ = link
        .call(
            janus_ssh_lib::ipc::method::ENGINE_SHUTDOWN,
            serde_json::json!({}),
        )
        .await;
    let outcome = daemon.join().expect("the daemon thread ends");

    // ... and now the assertions.
    assert!(
        matches!(alive, Ok(Some(_))),
        "the daemon is still running after 40 seconds"
    );
    // And the retries are still going: the attempts land at 0s, 1s, 3s,
    // 7s, 15s and 31s — six of them.
    assert!(
        attempts >= 6,
        "the retries are still going after 40 seconds: {attempts}"
    );
    assert_eq!(
        outcome.exit_code, 0,
        "the daemon shut down cleanly: {}",
        outcome.stderr
    );

    std::env::remove_var("JANUS_DATA_DIR");
    std::env::remove_var("JANUS_SSH_BIN");
}

/// Wait for the daemon to register itself — and hand back the link.
async fn wait_for_engine(timeout: Duration) -> janus_ssh_lib::cli::engine_link::EngineLink {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match janus_ssh_lib::cli::engine_link::EngineLink::open_existing().await {
            Ok(Some(link)) => return link,
            Ok(None) => {}
            Err(e) => panic!("the daemon cannot be reached: {e}"),
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the daemon did not register itself"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The engine prunes the registry it inherits.
///
/// An engine that died — a crash, a reboot — leaves its entries behind,
/// and the process they name is gone. The next engine prunes them: a
/// stale entry would otherwise refuse every later start, for good.
///
/// **Only the dead one is pruned.** A live process is never touched: the
/// prune removes garbage, it does not decide what is running.
///
/// **And it is never killed either.** `engine::bootstrap` is called by
/// everybody — including the tests, which do **not** hold the engine
/// lock. Killing a live process there would take down an ssh process
/// that belongs to somebody else (another test, another app). The
/// orphan sweep — the half that kills the live ones — belongs to the
/// process that **owns** the engine, and it lives in `gui.rs` and
/// `cli/daemon.rs`, not here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_engine_sweeps_the_entries_of_an_engine_that_died() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();

    // A pid that is certainly not running.
    let mut dead = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = dead.id() as i32;
    dead.wait().unwrap();

    // A process that stays alive — the prune must not touch it.
    let mut alive = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    let alive_pid = alive.id() as i32;

    let registry = serde_json::json!([
        {
            "pid": dead_pid,
            "exe_path": "/usr/bin/ssh",
            "profile_id": Uuid::new_v4().to_string(),
            "started_at": "2026-11-29T10:00:00Z",
        },
        {
            "pid": alive_pid,
            "exe_path": "/usr/bin/ssh",
            "profile_id": Uuid::new_v4().to_string(),
            "started_at": "2026-11-29T10:00:00Z",
        },
    ]);
    std::fs::write(
        dir.path().join("managed_pids.json"),
        serde_json::to_string_pretty(&registry).unwrap(),
    )
    .unwrap();

    let _engine = engine::bootstrap(dir.path()).await.unwrap();

    let left = read_registry(dir.path());
    assert_eq!(left.len(), 1, "only the dead entry was swept: {left:?}");
    assert_eq!(
        left[0]["pid"].as_i64(),
        Some(alive_pid as i64),
        "the live entry survives the sweep: {left:?}"
    );
    // **The process is still running.** The bootstrap does not hold the
    // engine lock, so it must not kill anything: the live entry may
    // belong to a tunnel that is still forwarding.
    assert!(
        process_is_alive(alive_pid),
        "the bootstrap killed a live process it does not own"
    );

    let _ = alive.kill();
    let _ = alive.wait();
}

/// The engine shuts down even when a tunnel refuses to stop.
///
/// `engine_shutdown` stops the tunnels and then closes the accept loop.
/// The stop's error used to be passed on — and the reply said "failed",
/// so the accept loop stayed open and the daemon could not be shut down
/// at all: the CLI waited out its two-second grace period and reported a
/// failure for an engine that was never going to leave.
///
/// The shutdown does not depend on the stop: a tunnel that cannot be
/// stopped must not keep the engine alive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_engine_shuts_down_even_when_a_tunnel_refuses_to_stop() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    let (script, _log) = fake_ssh(dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let profile_id = write_profile(dir.path(), "demo", false);

    // The same engine, with a process that never reports its exit.
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let settings_dao: Arc<dyn SettingsDAO> = Arc::new(JsonSettingsDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store.clone()));
    let managed_pid_dao: Arc<dyn ManagedPIDDAO> = Arc::new(JsonManagedPIDDAO::new(store.clone()));
    let engine = ServicesContainer::bootstrap(
        profile_dao,
        settings_dao,
        managed_pid_dao,
        project_dao,
        Arc::new(SilentSshManager),
    )
    .await
    .unwrap();

    engine.tunnel_service.start(profile_id).await.unwrap();

    let ctx = Arc::new(janus_ssh_lib::ipc::server::ServerContext {
        engine: Arc::new(engine),
        role: "daemon".into(),
        started_at: chrono::Utc::now(),
        token: "token".into(),
        on_mutated: None,
    });

    // The tunnel refuses to stop — and the shutdown **succeeds** all the
    // same: the daemon has to be able to go away.
    let value = janus_ssh_lib::ipc::server::dispatch(
        &ctx,
        janus_ssh_lib::ipc::method::ENGINE_SHUTDOWN,
        serde_json::json!({}),
    )
    .await;
    assert!(value.is_ok(), "the shutdown must not be refused: {value:?}");

    std::env::remove_var("JANUS_SSH_BIN");
}
