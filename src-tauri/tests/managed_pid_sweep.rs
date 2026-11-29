//! The PID registry sweep — and the signal it must never send.
//!
//! `ManagedPIDService::sweep_orphans` clears the entries whose process
//! is gone, and it does that by sending `SIGKILL` to the process
//! **group** the entry names: `kill(-pid, …)`.
//!
//! The registry is a **plain JSON file the user can edit**
//! (`ManagedPID.pid` is an `i32`), so the pid in it is not necessarily
//! one this engine wrote. A **non-positive** one is not a pid at all:
//!
//! - `pid: 0` — `-0 == 0`, and `kill(0, …)` signals **every process in
//!   the caller's own process group**, the caller included. The CLI dies
//!   of `SIGKILL` — exit 137, no diagnostic — and in a script the whole
//!   process group goes with it.
//! - `pid: -N` — `kill(N, …)`: an arbitrary process, picked by whoever
//!   wrote the file.
//!
//! The sweep is on two hot paths — every engine start (`src/engine.rs`)
//! and every offline `tunnel start` (`src/cli/tunnel.rs`) — so the file
//! is one the user can reach. The guard belongs next to the kill.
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
fn write_registry(dir: &Path, pids: &[i32]) {
    let entries: Vec<serde_json::Value> = pids
        .iter()
        .map(|pid| {
            serde_json::json!({
                "pid": pid,
                "exe_path": "/usr/bin/ssh",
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

/// Sweep the registry in `dir` — the engine's own routine.
fn sweep(dir: &Path) {
    tokio::runtime::Runtime::new()
        .expect("a tokio runtime")
        .block_on(async {
            let store = AtomicJsonStore::new(dir).await.expect("the store");
            let dao = Arc::new(JsonManagedPIDDAO::new(store));
            let service = ManagedPIDService::new(dao);
            service.sweep_orphans().await.expect("the sweep");
        });
}

/// The child: the sweep, in a process group of its own.
///
/// The parent runs this test with `CHILD_DIR_ENV` set. Everything the
/// sweep could kill is inside this process group, so the regression is a
/// clean test failure instead of a dead test run.
#[test]
fn the_sweep_child() {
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

    write_registry(dir, &[-marker_pid]);
    sweep(dir);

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
    write_registry(dir, &[0]);
    sweep(dir);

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
