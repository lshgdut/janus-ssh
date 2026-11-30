//! The PID registry — and the two halves of its clean-up.
//!
//! The registry is a **plain JSON file the user can edit**
//! (`ManagedPID.pid` is an `i32`), so the pid in it is not necessarily
//! one this engine wrote. Two things follow, and they pull in opposite
//! directions:
//!
//! - a **dead** entry has to go — otherwise it refuses every later
//!   start, for good, with no way out;
//! - a **live** entry must not be killed on a whim — the pid may have
//!   been recycled by the system, and killing it would kill somebody
//!   else's process.
//!
//! The two are therefore **two functions**, not one:
//!
//! - [`prune_dead_entries`] removes the entries whose process is gone.
//!   It never signals anything, so it is safe wherever it is called —
//!   the CLI's offline path uses it, because there a live entry may
//!   belong to a tunnel that is still forwarding.
//! - [`reap_live_orphans`] kills the processes that are still alive.
//!   It is the Swift engine's orphan sweep — the app crashed, its ssh
//!   children are still running and still holding local ports — and it
//!   may **only** be called by a process that owns the engine.
//!
//! **The reproduction runs in a process group of its own.** A
//! `kill(0, …)` in the test process would take the whole test run with
//! it; in a child of its own it reaches that child only, and the parent
//! sees what happened.

// The whole file is Unix: it is about process groups and signals.
#![cfg(unix)]

use janus_ssh_lib::persistence::atomic_json_store::AtomicJsonStore;
use janus_ssh_lib::persistence::managed_pid_dao::JsonManagedPIDDAO;
use janus_ssh_lib::posix;
use janus_ssh_lib::services::managed_pid_service::ManagedPIDService;
use std::path::Path;
use std::sync::Arc;

/// The environment variable that turns the child test into the child.
const CHILD_DIR_ENV: &str = "JANUS_SWEEP_CHILD_DIR";

/// The test the parent re-runs in its own process group.
const CHILD_TEST: &str = "the_sweep_child";

/// Write the PID registry — one entry per pid.
///
/// The `exe_path` is the **proof** the reap needs: it is the path of
/// the binary the process was started from, and the reap compares it
/// with the path the process is running *now*.
fn write_registry(dir: &Path, pids: &[i32], exe_path: &str) {
    let entries: Vec<serde_json::Value> = pids
        .iter()
        .map(|pid| {
            serde_json::json!({
                "pid": pid,
                "exe_path": exe_path,
                "profile_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
                "started_at": "2026-11-29T10:00:00Z",
            })
        })
        .collect();
    std::fs::write(
        dir.join("managed_pids.json"),
        serde_json::to_string_pretty(&entries).unwrap(),
    )
    .unwrap();
}

/// The pids in the registry — **parsed**, never matched as text.
fn registry_pids(dir: &Path) -> Vec<i64> {
    let Ok(raw) = std::fs::read_to_string(dir.join("managed_pids.json")) else {
        // No registry at all — nothing is registered.
        return Vec::new();
    };
    let entries: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap();
    entries
        .iter()
        .filter_map(|entry| entry["pid"].as_i64())
        .collect()
}

/// A service over the registry in `dir`.
async fn service(dir: &Path) -> ManagedPIDService {
    let store = AtomicJsonStore::new(dir).await.expect("the store");
    let dao = Arc::new(JsonManagedPIDDAO::new(store));
    ManagedPIDService::new(dao)
}

/// The child: the sweep, in a process group of its own.
///
/// The parent runs this test with `CHILD_DIR_ENV` set. Everything the
/// sweep could kill is inside this process group, so the regression is a
/// clean test failure instead of a dead test run.
#[tokio::test]
async fn the_sweep_child() {
    let Ok(dir) = std::env::var(CHILD_DIR_ENV) else {
        // The ordinary run — the parent drives the real check.
        return;
    };
    let dir = Path::new(&dir);

    // **A negative pid.** `kill(-pid, …)` would signal *this* process —
    // an unrelated victim, the same bug as the pid of 0.
    let mut marker = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("the marker process must start");
    let marker_pid = marker.id() as i32;

    write_registry(dir, &[-marker_pid], "/usr/bin/ssh");
    prune(dir).await;

    // The marker must still be running: the sweep must not signal a
    // process the registry merely names.
    //
    // **`try_wait`, not `process_is_alive`:** a killed child stays a
    // zombie until it is waited for, and a zombie still answers
    // `kill(pid, 0)`.
    match marker.try_wait() {
        Ok(None) => {}
        Ok(Some(status)) => panic!(
            "the sweep killed an unrelated process (pid {marker_pid}): {status}"
        ),
        Err(e) => panic!("the marker process cannot be checked: {e}"),
    }
    assert!(
        registry_pids(dir).is_empty(),
        "the bogus entry was not swept: {:?}",
        registry_pids(dir)
    );

    // **A pid of 0.** `kill(-0, …)` is `kill(0, …)`: it signals every
    // process in the caller's own group — this one included.
    write_registry(dir, &[0], "/usr/bin/ssh");
    prune(dir).await;

    assert!(
        registry_pids(dir).is_empty(),
        "the bogus entry was not swept: {:?}",
        registry_pids(dir)
    );
    // This process is still here — the sweep did not signal the caller's
    // own group. (If it had, this test would not be running at all: the
    // parent would see the child die of a signal.)
    assert!(
        posix::process_is_alive(std::process::id() as i32),
        "the sweep signalled the caller's own process group"
    );

    let _ = marker.kill();
    let _ = marker.wait();
}

/// Prune the registry in `dir` — the offline path's clean-up.
async fn prune(dir: &Path) {
    service(dir).await.prune_dead_entries().await.expect("the prune");
}

/// A registry pid that is not a process must not take the caller with it.
///
/// The child runs in a **process group of its own** (`process_group(0)`):
/// a `kill(0, …)` inside it reaches that group only, so the regression
/// shows up as a child that died of a signal — the "exit 137, no
/// diagnostic" failure — instead of taking the whole test run down.
#[test]
fn a_non_positive_pid_does_not_signal_the_caller() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};

    let dir = tempfile::tempdir().unwrap();

    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", CHILD_TEST, "--nocapture"]);
    cmd.env(CHILD_DIR_ENV, dir.path());
    // The child gets a process group of its own — see the module comment.
    cmd.process_group(0);

    let output = cmd.output().expect("the child must run");

    // The child was **not** killed: a `SIGKILL` shows up as a signal, not
    // as an exit code.
    assert_eq!(
        output.status.signal(),
        None,
        "the sweep killed the caller's own process group (signal {:?})\n{}",
        output.status.signal(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "the child failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    // And the registry is clean — both bogus entries were swept.
    assert!(
        registry_pids(dir.path()).is_empty(),
        "the bogus entries were not swept: {:?}",
        registry_pids(dir.path())
    );
}

/// The prune removes the **dead** entries and keeps the **live** ones.
///
/// A live entry may belong to a tunnel that is still forwarding — the
/// offline path must not touch it.
#[tokio::test]
async fn the_prune_removes_the_dead_entries_and_keeps_the_live_ones() {
    let dir = tempfile::tempdir().unwrap();

    // A pid that is certainly not running.
    let mut dead = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = dead.id() as i32;
    dead.wait().unwrap();

    // A process that stays alive.
    let mut alive = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    let alive_pid = alive.id() as i32;

    write_registry(dir.path(), &[dead_pid, alive_pid], "/usr/bin/ssh");
    let removed = service(dir.path())
        .await
        .prune_dead_entries()
        .await
        .expect("the prune");

    assert_eq!(removed, 1, "the dead entry was removed");
    assert_eq!(
        registry_pids(dir.path()),
        vec![alive_pid as i64],
        "the live entry survives the prune"
    );
    assert!(
        posix::process_is_alive(alive_pid),
        "the live process was not touched"
    );

    let _ = alive.kill();
    let _ = alive.wait();
}

/// The reap kills a live process **it can prove is ours**.
///
/// The proof is the executable path: the path recorded when the process
/// was spawned has to be the path the process is running *now*. This is
/// the Swift engine's orphan sweep — the app crashed, its ssh children
/// are still running and still holding local ports, and a fresh engine
/// has to take them down.
#[tokio::test]
async fn the_reap_kills_a_process_it_can_prove_is_ours() {
    let dir = tempfile::tempdir().unwrap();

    // The orphan: a process of its own group, the way the engine's ssh
    // children are.
    let mut orphan = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let orphan_pid = orphan.id() as i32;

    // The path it is really running — the proof.
    let exe_path = posix::process_exe_path(orphan_pid).expect("the path of the orphan");
    assert!(exe_path.ends_with("sleep"), "got: {exe_path}");

    write_registry(dir.path(), &[orphan_pid], &exe_path);
    let killed = service(dir.path())
        .await
        .reap_live_orphans()
        .await
        .expect("the reap");

    assert_eq!(killed, 1, "the orphan was killed");
    // The process is gone.
    let status = orphan.wait().expect("the orphan is reaped");
    use std::os::unix::process::ExitStatusExt;
    assert!(
        status.signal().is_some(),
        "the orphan was killed by a signal: {status:?}"
    );
    // And the registry is clean.
    assert!(
        registry_pids(dir.path()).is_empty(),
        "the entry was not removed: {:?}",
        registry_pids(dir.path())
    );
}

/// The reap does **not** kill a process it cannot prove is ours.
///
/// The registry is a plain JSON file the user can edit, and the system
/// recycles pids: the number in the file may name somebody else's
/// process by now. **A wrong kill is worse than a stale port** — so the
/// entry goes, and the process stays.
#[tokio::test]
async fn the_reap_does_not_kill_a_process_it_cannot_prove() {
    let dir = tempfile::tempdir().unwrap();

    // A process that stays alive — and is **not** an ssh.
    let mut stranger = std::process::Command::new("sleep").arg("30").spawn().unwrap();
    let stranger_pid = stranger.id() as i32;

    // The registry claims it is an ssh. It is not: the proof fails.
    write_registry(dir.path(), &[stranger_pid], "/usr/bin/ssh");
    let killed = service(dir.path())
        .await
        .reap_live_orphans()
        .await
        .expect("the reap");

    assert_eq!(killed, 0, "nothing was killed");
    // **The process is still there.** `try_wait`, not
    // `process_is_alive`: a killed child stays a zombie until it is
    // waited for, and a zombie still answers `kill(pid, 0)`.
    match stranger.try_wait() {
        Ok(None) => {}
        Ok(Some(status)) => panic!("the reap killed an innocent process: {status}"),
        Err(e) => panic!("the process cannot be checked: {e}"),
    }
    // The entry is gone all the same — it names nothing we own.
    assert!(
        registry_pids(dir.path()).is_empty(),
        "the entry was not removed: {:?}",
        registry_pids(dir.path())
    );

    let _ = stranger.kill();
    let _ = stranger.wait();
}

/// The reap removes the entries of the processes that are already gone.
///
/// A dead entry is garbage: it would refuse every later start, for good,
/// with no way out.
#[tokio::test]
async fn the_reap_removes_the_entries_of_the_processes_that_are_gone() {
    let dir = tempfile::tempdir().unwrap();

    let mut dead = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = dead.id() as i32;
    dead.wait().unwrap();

    write_registry(dir.path(), &[dead_pid], "/usr/bin/ssh");
    let killed = service(dir.path())
        .await
        .reap_live_orphans()
        .await
        .expect("the reap");

    assert_eq!(killed, 0, "nothing was killed");
    assert!(
        registry_pids(dir.path()).is_empty(),
        "the dead entry was not removed: {:?}",
        registry_pids(dir.path())
    );
}
