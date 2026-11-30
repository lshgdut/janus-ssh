//! The `tunnel` and `daemon` subcommands without an engine.
//!
//! Almost every assertion here is **offline**: no engine is started, no
//! ssh process is spawned. That is the point — these are the paths a
//! script hits when the app is not running, and the ones that must
//! *not* leave a background process behind.
//!
//! The one command that does start something — `tunnel start` — starts a
//! **stub** (`JANUS_SSH_DAEMON_BIN`): a script that writes a marker file
//! and exits. The test binary must never be re-executed: in an
//! integration test `current_exe()` is the test binary itself, and running
//! it with `serve` would run the whole test suite again.
//!
//! The **last** test in this file is the exception: it drives a real
//! engine (the `support` helper) to check what `stop-all` counts.
//!
//! `JANUS_DATA_DIR` is a **process-wide** environment variable, so the
//! tests in this file cannot run in parallel. Every test takes the lock
//! first.

mod support;

use janus_ssh_lib::cli::{run, CliOutcome};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// Serializes the tests — they all write the same environment variable.
static ENV: Mutex<()> = Mutex::new(());

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}

/// The daemon's registration file — its presence means an engine is there.
fn endpoint_path(dir: &Path) -> std::path::PathBuf {
    dir.join("run").join("engine.json")
}

/// No engine was started.
#[track_caller]
fn assert_no_engine(dir: &Path) {
    assert!(
        !endpoint_path(dir).exists(),
        "the command must not have started a daemon"
    );
}

/// The pids in the PID registry — **parsed**, never matched as text.
///
/// A pid is a number, and a number of four or five digits can turn up
/// inside a profile id or a timestamp as well. A substring match on the
/// file would find those too, and the assertion would flake on a
/// coincidence. The registry is read as data: the `pid` field of every
/// entry.
#[cfg(unix)]
fn read_registry(dir: &Path) -> Vec<i64> {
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

#[test]
fn tunnel_and_daemon_commands_without_an_engine() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let status = run_argv(&["tunnel", "status"]);
    assert_eq!(status.exit_code, 0, "stderr: {}", status.stderr);
    assert!(
        status.stdout.contains("no tunnels"),
        "stdout: {}",
        status.stdout
    );

    let start = run_argv(&["tunnel", "start", "nope"]);
    assert_eq!(start.exit_code, 1);
    assert!(start.stderr.contains("not found"), "stderr: {}", start.stderr);

    let daemon = run_argv(&["daemon", "status"]);
    assert_eq!(daemon.exit_code, 0, "stderr: {}", daemon.stderr);
    assert!(
        daemon.stdout.contains("not running"),
        "stdout: {}",
        daemon.stdout
    );

    std::env::remove_var("JANUS_DATA_DIR");
}

/// A name that does not exist must not bring a daemon with it.
#[test]
fn starting_an_unknown_profile_does_not_start_a_daemon() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let start = run_argv(&["tunnel", "start", "nope"]);
    assert_eq!(start.exit_code, 1, "stderr: {}", start.stderr);
    assert_eq!(start.kind.as_deref(), Some("ProfileNotFound"));
    assert!(start.stderr.contains("not found"), "stderr: {}", start.stderr);
    assert_no_engine(dir.path());

    std::env::remove_var("JANUS_DATA_DIR");
}

/// The engine skips a disabled profile silently — the CLI must not.
#[test]
fn a_disabled_profile_is_refused_without_starting_a_daemon() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "off",
        "--host",
        "localhost",
        "--set",
        "behavior.enabled=false",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    let start = run_argv(&["tunnel", "start", "off"]);
    assert_eq!(start.exit_code, 1, "stdout: {}", start.stdout);
    assert_eq!(start.kind.as_deref(), Some("ProfileDisabled"));
    assert!(
        start.stderr.contains("is disabled"),
        "stderr: {}",
        start.stderr
    );
    assert_no_engine(dir.path());

    std::env::remove_var("JANUS_DATA_DIR");
}

/// Stopping what is not running is a success — idempotent, so a script can
/// call `stop` without asking `status` first.
#[test]
fn stopping_a_tunnel_that_is_not_running_is_a_success() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "demo",
        "--host",
        "localhost",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    let stop = run_argv(&["tunnel", "stop", "demo"]);
    assert_eq!(stop.exit_code, 0, "stderr: {}", stop.stderr);
    assert!(
        stop.stdout.contains("is not running"),
        "stdout: {}",
        stop.stdout
    );
    // A daemon would have nothing to stop — it must not be started.
    assert_no_engine(dir.path());

    // A profile that does not exist is a different answer: a runtime
    // error, not an idempotent success.
    let missing = run_argv(&["tunnel", "stop", "nope"]);
    assert_eq!(missing.exit_code, 1, "stderr: {}", missing.stderr);
    assert_eq!(missing.kind.as_deref(), Some("ProfileNotFound"));

    std::env::remove_var("JANUS_DATA_DIR");
}

/// `stop-all` without an engine stops nothing — and starts nothing.
#[test]
fn stopping_everything_without_an_engine_does_not_start_a_daemon() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let stop = run_argv(&["tunnel", "stop-all"]);
    assert_eq!(stop.exit_code, 0, "stderr: {}", stop.stderr);
    assert!(
        stop.stdout.contains("no tunnels running"),
        "stdout: {}",
        stop.stdout
    );
    assert_no_engine(dir.path());

    std::env::remove_var("JANUS_DATA_DIR");
}

/// Without an engine the status is a degraded view: the PID registry the
/// last engine left behind.
#[test]
fn the_status_falls_back_to_the_pid_registry() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let registry = serde_json::json!([{
        "pid": 4242,
        "exe_path": "/usr/bin/ssh",
        "profile_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
        "started_at": "2026-11-29T10:00:00Z",
    }]);
    std::fs::write(
        dir.path().join("managed_pids.json"),
        serde_json::to_string_pretty(&registry).unwrap(),
    )
    .unwrap();

    let status = run_argv(&["tunnel", "status"]);
    assert_eq!(status.exit_code, 0, "stderr: {}", status.stderr);
    assert!(status.stdout.contains("4242"), "stdout: {}", status.stdout);
    assert!(
        status.stdout.contains("3f2504e0-4f89-41d3-9a0c-0305e82c3301"),
        "stdout: {}",
        status.stdout
    );
    assert_no_engine(dir.path());

    std::env::remove_var("JANUS_DATA_DIR");
}

/// Stopping a daemon that is not there is a success too.
#[test]
fn stopping_a_daemon_that_is_not_running_is_a_success() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let stop = run_argv(&["daemon", "stop"]);
    assert_eq!(stop.exit_code, 0, "stderr: {}", stop.stderr);
    assert!(
        stop.stdout.contains("not running"),
        "stdout: {}",
        stop.stdout
    );

    std::env::remove_var("JANUS_DATA_DIR");
}

/// A **live** ssh process must block a second start.
///
/// That is the whole point of the check: a second `start()` bumps the
/// engine's generation counter, and the first observation task then drops
/// every event from the original process — the ssh process outlives its
/// supervision (spec §7.2, risk R8).
#[cfg(unix)]
#[test]
fn a_live_ssh_process_blocks_a_second_start() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "demo",
        "--host",
        "localhost",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    // The registry is keyed by the profile's id.
    let raw = std::fs::read_to_string(dir.path().join("profiles.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let profile_id = written["profiles"][0]["id"].as_str().unwrap().to_string();

    // A process that stays alive, standing in for the ssh process.
    let mut dummy = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let pid = dummy.id() as i32;

    let registry = serde_json::json!([{
        "pid": pid,
        "exe_path": "/usr/bin/ssh",
        "profile_id": profile_id,
        "started_at": "2026-11-29T10:00:00Z",
    }]);
    std::fs::write(
        dir.path().join("managed_pids.json"),
        serde_json::to_string_pretty(&registry).unwrap(),
    )
    .unwrap();

    // The stub the CLI would start instead of a real daemon — the command
    // must not even reach it.
    let (stub, marker) = daemon_stub(dir.path());
    std::env::set_var("JANUS_SSH_DAEMON_BIN", &stub);

    let start = run_argv(&["tunnel", "start", "demo"]);
    assert_eq!(start.exit_code, 1, "stdout: {}", start.stdout);
    assert_eq!(start.kind.as_deref(), Some("ProfileAlreadyRunning"));
    assert!(
        start
            .stderr
            .contains(&format!("is already running (pid {pid})")),
        "stderr: {}",
        start.stderr
    );
    // The daemon must not even have been started.
    assert!(
        !marker.exists(),
        "the command was refused before the engine was reached"
    );
    assert_no_engine(dir.path());

    let _ = dummy.kill();
    let _ = dummy.wait();
    std::env::remove_var("JANUS_SSH_DAEMON_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
}

/// A **stale** registry entry must not block a start — for good.
///
/// An engine that died (a crash, a reboot) leaves its entries behind.
/// The process they name is gone, but offline the registry is the only
/// authority — and nothing would ever clear it: every later
/// `tunnel start` would answer "already running (pid N)" for a process
/// that died days ago.
///
/// The sweep is what clears it: the engine's own routine removes the
/// entries whose process is **gone** — it can never call a dead pid
/// "running" — and it runs before the registry is consulted.
#[cfg(unix)]
#[test]
fn a_stale_registry_entry_does_not_block_a_start() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "demo",
        "--host",
        "localhost",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    let raw = std::fs::read_to_string(dir.path().join("profiles.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let profile_id = written["profiles"][0]["id"].as_str().unwrap().to_string();

    // A pid that is certainly not running — the entry is stale.
    let mut dead = std::process::Command::new("true").spawn().unwrap();
    let pid = dead.id() as i32;
    dead.wait().unwrap();

    let registry = serde_json::json!([{
        "pid": pid,
        "exe_path": "/usr/bin/ssh",
        "profile_id": profile_id,
        "started_at": "2026-11-29T10:00:00Z",
    }]);
    std::fs::write(
        dir.path().join("managed_pids.json"),
        serde_json::to_string_pretty(&registry).unwrap(),
    )
    .unwrap();

    // The stub the CLI would start instead of a real daemon.
    let (stub, marker) = daemon_stub(dir.path());
    std::env::set_var("JANUS_SSH_DAEMON_BIN", &stub);

    let start = run_argv(&["tunnel", "start", "demo"]);

    // The start was **not** refused for a process that is gone.
    assert_ne!(
        start.kind.as_deref(),
        Some("ProfileAlreadyRunning"),
        "the stale entry blocked the start: {}",
        start.stderr
    );
    // The engine was reached — the stub was started.
    assert!(
        marker.exists(),
        "the stale entry did not block the start: {}",
        start.stderr
    );
    // And the stale entry is gone from the registry.
    let swept = read_registry(dir.path());
    assert!(
        !swept.contains(&(pid as i64)),
        "the stale entry was swept: {swept:?}"
    );

    std::env::remove_var("JANUS_SSH_DAEMON_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
}

/// The engine **skipped** the start — the CLI must not say "started".
///
/// `TunnelService::start` skips a disabled profile silently, and the
/// engine answers `null`. The CLI checks `behavior.enabled` itself, but
/// that check reads the profile the CLI can see: offline the engine reads
/// it again, seconds later, and the profile may be disabled in between.
/// The engine's answer is the guarantee, so a `null` has to be an error —
/// "started" for a tunnel that was never started is a lie a script would
/// believe (spec §7.2).
#[cfg(unix)]
#[test]
fn a_start_the_engine_skipped_is_not_reported_as_started() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let engine = support::FakeEngine::start();
    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    let start = run_argv(&["tunnel", "start", "demo"]);

    assert_eq!(start.exit_code, 1, "stdout: {}", start.stdout);
    assert_eq!(start.kind.as_deref(), Some("ProfileDisabled"));
    assert!(
        !start.stdout.contains("started"),
        "the CLI must not claim a start: {}",
        start.stdout
    );
    assert!(
        start.stderr.contains("is disabled"),
        "stderr: {}",
        start.stderr
    );

    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// The daemon that **lost the race** is not a failed start.
///
/// Two `tunnel start`s at the same time: the loser's daemon dies on the
/// engine lock, while the winner's daemon is registering itself. The
/// loser used to report "the daemon exited immediately" — for an engine
/// that was about to be there.
#[cfg(unix)]
#[test]
fn a_daemon_that_lost_the_race_is_not_a_failed_start() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());

    // The daemon the CLI starts: it dies at once, the way the loser's does.
    // The marker it leaves behind is what the engine waits for.
    let stub_dir = tempfile::tempdir().unwrap();
    let (stub, marker) = daemon_stub(stub_dir.path());

    // The engine that is coming up. It registers itself a moment **after**
    // the daemon that lost the race died — the window the CLI's re-probe
    // covers.
    let engine = support::FakeEngine::start_when(marker.clone(), Duration::from_millis(200));
    let data_dir = engine.data_dir.path().to_path_buf();
    std::env::set_var("JANUS_DATA_DIR", &data_dir);

    // The profile the CLI resolves — offline, from the file.
    write_profile_file(&data_dir, "demo");

    std::env::set_var("JANUS_SSH_DAEMON_BIN", &stub);

    let start = run_argv(&["tunnel", "start", "demo"]);

    assert_ne!(
        start.kind.as_deref(),
        Some("EngineSpawnFailed"),
        "the daemon race must not be a failure: {}",
        start.stderr
    );
    // The engine was reached — the start went through it.
    assert!(engine.calls() >= 1, "the engine was not reached");

    std::env::remove_var("JANUS_SSH_DAEMON_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// `daemon stop` refuses the GUI **at once**.
///
/// The GUI owns the engine the user is working in — stopping it would
/// take their tunnels down with it (spec §4.2). The refusal used to come
/// *after* the grace period: the CLI asked the GUI to shut down, the GUI
/// said no, and only then did the CLI notice. Two seconds for an answer
/// that was already known.
#[cfg(unix)]
#[test]
fn daemon_stop_refuses_the_gui_at_once() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let engine = support::Engine::start();
    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());
    // The engine that is running is the GUI, not a daemon.
    engine.rewrite_endpoint(|endpoint| endpoint.role = "gui".into());

    let started = std::time::Instant::now();
    let stop = run_argv(&["daemon", "stop"]);
    let elapsed = started.elapsed();

    assert_eq!(stop.exit_code, 1, "stderr: {}", stop.stderr);
    assert_eq!(stop.kind.as_deref(), Some("EngineIsGui"));
    assert!(
        elapsed < Duration::from_secs(1),
        "the answer took {elapsed:?} — it must not wait out the grace period"
    );
    assert!(
        stop.stderr.contains("refusing to stop it"),
        "stderr: {}",
        stop.stderr
    );

    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// Write a profile file — as the CLI reads it when no engine is running.
fn write_profile_file(dir: &Path, name: &str) {
    let profile = serde_json::json!({
        "id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
        "name": name,
        "ssh_host_alias": "localhost",
        "forwards": [],
        "behavior": { "enabled": true, "auto_reconnect": false, "auto_start": false },
        "created_at": "2026-11-30T00:00:00Z",
        "updated_at": "2026-11-30T00:00:00Z",
    });
    let envelope = serde_json::json!({ "version": 1, "profiles": [profile] });
    std::fs::write(
        dir.join("profiles.json"),
        serde_json::to_string_pretty(&envelope).unwrap(),
    )
    .unwrap();
}

/// A stub daemon: it writes a marker file and exits.
///
/// It stands in for the real daemon so that a test can tell "the command
/// reached the engine" from "the command was refused before that" —
/// without starting anything that would outlive the test.
#[cfg(unix)]
fn daemon_stub(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let stub = dir.join("fake-daemon");
    let marker = dir.join("daemon-was-started");
    std::fs::write(
        &stub,
        format!("#!/bin/sh\necho invoked > \"{}\"\nexit 1\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    (stub, marker)
}

/// A fake ssh that dies at once — `/usr/bin/false`.
///
/// It ignores every argument and exits with 1: the verdict a broken ssh
/// gives, and it gives it in about a millisecond.
///
/// **A binary, not a shell script.** The script's cost is not the
/// `exit 1` — it is the **interpreter's start-up**. On this machine
/// `/bin/sh` needs ~0.6s (300 runs: p50 622ms, p99 992ms, max
/// 1041ms), and that time is charged to the tunnel's **one-second
/// settle window** (`START_SETTLE_TIMEOUT`). A start that misses the
/// window reports a tunnel that is not running as "started" — the
/// exit code is 0 instead of 1, and the test fails. `/usr/bin/false`
/// starts in ~1.5ms (max 10ms over the same 300 runs), so the window
/// keeps a hundredfold margin instead of a hair's breadth.
fn ssh_that_dies() -> std::path::PathBuf {
    let path = std::path::PathBuf::from("/usr/bin/false");
    assert!(
        path.exists(),
        "the fake ssh must be there: {}",
        path.display()
    );
    path
}

/// `stop-all` counts the tunnels it **stopped**.
///
/// A tunnel that is waiting for its retry is down — but it is not idle:
/// the stop cancels the retry. The count has to include it: "stopped: 0"
/// for a tunnel that was just cancelled is a lie (the user would think
/// nothing was running).
#[cfg(unix)]
#[test]
fn stopping_everything_counts_a_tunnel_that_is_waiting_for_its_retry() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let engine = support::Engine::start();
    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // A fake ssh that dies at once: the tunnel goes down and waits for
    // its retry.
    std::env::set_var("JANUS_SSH_BIN", ssh_that_dies());

    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "doomed",
        "--host",
        "localhost",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    let start = run_argv(&["tunnel", "start", "doomed"]);
    // The ssh process dies at once — the start says so instead of
    // claiming a tunnel that is not running.
    assert_eq!(start.exit_code, 1, "stdout: {}", start.stdout);
    assert_eq!(start.kind.as_deref(), Some("TunnelStartFailed"));
    assert!(start.stderr.contains("ssh exited"), "stderr: {}", start.stderr);

    // The ssh process dies at once — the tunnel waits for its retry.
    // (Waiting for the state, not guessing a sleep: the process has to
    // come up and die first.)
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let status = loop {
        let status = run_argv(&["tunnel", "status", "--json"]);
        assert_eq!(status.exit_code, 0, "stderr: {}", status.stderr);
        if status.stdout.contains("Reconnecting") {
            break status;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the tunnel never started waiting for its retry: {}",
            status.stdout
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        status.stdout.contains("\"last_error\":\"ssh exited"),
        "the reason is kept: {}",
        status.stdout
    );

    // "Stop everything" — and the waiting tunnel is counted.
    let stop = run_argv(&["tunnel", "stop-all", "--json"]);
    assert_eq!(stop.exit_code, 0, "stderr: {}", stop.stderr);
    assert!(
        stop.stdout.contains("\"stopped\":1"),
        "the waiting tunnel was counted: {}",
        stop.stdout
    );

    std::env::remove_var("JANUS_SSH_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// A start whose ssh **dies at once** reports the failure.
///
/// `ssh -N -T` exits as soon as it cannot do its job: the local port is
/// taken, the host refuses the key, the binary is broken. The engine
/// watches the process go and records why; the CLI has to report it.
/// "started" for a tunnel that is not running is a lie a script would
/// believe (spec §8).
#[cfg(unix)]
#[test]
fn a_start_whose_ssh_dies_at_once_reports_the_failure() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let engine = support::Engine::start();
    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // A fake ssh that dies at once.
    std::env::set_var("JANUS_SSH_BIN", ssh_that_dies());

    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "doomed",
        "--host",
        "localhost",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    let start = run_argv(&["tunnel", "start", "doomed"]);
    assert_eq!(start.exit_code, 1, "stdout: {}", start.stdout);
    assert_eq!(start.kind.as_deref(), Some("TunnelStartFailed"));
    // The reason is the engine's own wording — the user needs to see it.
    assert!(
        start.stderr.contains("ssh exited"),
        "the ssh failure is reported: stderr: {}",
        start.stderr
    );

    std::env::remove_var("JANUS_SSH_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// A start whose ssh **stays up** succeeds.
///
/// The counterpart of the test above: the CLI waits for the verdict, and
/// a tunnel that is up is reported as started.
#[cfg(unix)]
#[test]
fn a_start_whose_ssh_stays_up_reports_success() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let engine = support::Engine::start();
    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // A fake ssh that stays up.
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("fake-ssh-sleeps");
    std::fs::write(&script, "#!/bin/sh\nsleep 300\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::env::set_var("JANUS_SSH_BIN", &script);

    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "demo",
        "--host",
        "localhost",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    let start = run_argv(&["tunnel", "start", "demo"]);
    assert_eq!(start.exit_code, 0, "stderr: {}", start.stderr);
    assert!(
        start.stdout.contains("started demo"),
        "stdout: {}",
        start.stdout
    );

    // The tunnel is really up.
    let status = run_argv(&["tunnel", "status", "--json"]);
    assert_eq!(status.exit_code, 0, "stderr: {}", status.stderr);
    assert!(status.stdout.contains("\"state\":\"Running\""), "stdout: {}", status.stdout);

    // The fake ssh process is really running — stop it, so the test does
    // not leave it behind.
    let stop = run_argv(&["tunnel", "stop", "demo"]);
    assert_eq!(stop.exit_code, 0, "stderr: {}", stop.stderr);

    std::env::remove_var("JANUS_SSH_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}
