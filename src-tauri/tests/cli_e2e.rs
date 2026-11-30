//! The CLI, end to end.
//!
//! One command after another, the way a script drives it:
//! `profile add` → `profile list` → `profile show` → `tunnel start` →
//! `tunnel status` → `tunnel stop` → `profile rm`.
//!
//! **Nothing leaves the machine.** `JANUS_SSH_BIN` points the engine at a
//! script that stands in for ssh — it writes a line to a log and then
//! sleeps — and `JANUS_DATA_DIR` points the whole thing at a scratch
//! directory, so the user's own profiles are never touched.
//!
//! Two ways to run it:
//!
//! - **offline** — no engine at all. The configuration commands work on
//!   the files directly, through the same `ProfileService` the engine
//!   uses; the tunnel commands answer "not running".
//! - **through an engine** — the `support::Engine` helper runs the real
//!   engine on the other end of a socket, so `tunnel start` really spawns
//!   the fake ssh, the PID registry really fills up, and the stop really
//!   kills the process.
//!
//! `JANUS_DATA_DIR` and `JANUS_SSH_BIN` are **process-wide** environment
//! variables, so the tests in this file cannot run in parallel. Every test
//! takes the lock first.

#![cfg(unix)]

mod support;

use janus_ssh_lib::cli::{run, CliOutcome};
use janus_ssh_lib::posix::process_is_alive;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// Serializes the tests — they all write the same environment variables.
static ENV: Mutex<()> = Mutex::new(());

/// Take the environment lock, ignoring a poisoned one.
fn env_guard() -> std::sync::MutexGuard<'static, ()> {
    ENV.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Run the CLI the way `main.rs` does — with a program name in front.
fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}

/// Read a JSON file — parsed, never matched as text.
///
/// A pid is a number, and a number of four or five digits turns up inside
/// a uuid or a timestamp as well. A substring match on the file would find
/// those too, and the assertion would flake on a coincidence.
fn read_json(path: &Path) -> serde_json::Value {
    let raw = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("cannot parse {}: {e}", path.display()))
}

/// The entries of the PID registry — empty when the file is not there.
fn read_registry(path: &Path) -> Vec<serde_json::Value> {
    match std::fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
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
fn wait_for_start_count(log: &Path, n: usize, timeout: Duration) -> usize {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let count = start_count(log);
        if count >= n || std::time::Instant::now() >= deadline {
            return count;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The profile lifecycle, **offline**.
///
/// No engine is running: the configuration commands work on the files
/// directly, through the same `ProfileService` the engine uses. The file
/// on disk is checked after every step — the disk format is part of the
/// contract, and a CLI that agreed with itself but not with the file
/// would be broken.
#[test]
fn the_profile_lifecycle_offline() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    // --- list on an empty store ---
    let list = run_argv(&["profile", "list"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("NAME"), "stdout: {}", list.stdout);

    // --- add ---
    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "alpha",
        "--host",
        "example",
        "--forward",
        "8080:db.internal:5432",
        "--set",
        "behavior.auto_reconnect=false",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    // --- the file on disk ---
    let json = read_json(&dir.path().join("profiles.json"));
    assert_eq!(json["version"], 1, "the envelope is versioned: {json}");
    assert_eq!(json["profiles"][0]["name"], "alpha");
    assert_eq!(json["profiles"][0]["ssh_host_alias"], "example");
    assert_eq!(json["profiles"][0]["forwards"][0]["local_port"], 8080);
    assert_eq!(json["profiles"][0]["forwards"][0]["remote_host"], "db.internal");
    assert_eq!(json["profiles"][0]["forwards"][0]["remote_port"], 5432);
    assert_eq!(json["profiles"][0]["behavior"]["auto_reconnect"], false);

    // --- list shows it ---
    let list = run_argv(&["profile", "list"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("alpha"), "stdout: {}", list.stdout);

    // --- show ---
    let show = run_argv(&["profile", "show", "alpha"]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    assert!(show.stdout.contains("db.internal"), "stdout: {}", show.stdout);

    // --- edit ---
    let edit = run_argv(&["profile", "edit", "alpha", "--set", "name=beta"]);
    assert_eq!(edit.exit_code, 0, "stderr: {}", edit.stderr);
    let json = read_json(&dir.path().join("profiles.json"));
    assert_eq!(json["profiles"][0]["name"], "beta", "the file has the new name");

    // --- duplicate ---
    let dup = run_argv(&["profile", "duplicate", "beta"]);
    assert_eq!(dup.exit_code, 0, "stderr: {}", dup.stderr);
    let list = run_argv(&["profile", "list"]);
    assert!(list.stdout.contains("beta Copy"), "stdout: {}", list.stdout);

    // --- rm needs --yes ---
    //
    // The test process usually has no terminal (stdin is not a TTY), so
    // the CLI cannot ask and says so instead. But when somebody runs
    // `cargo test` in an interactive terminal, stdin *is* a terminal and
    // the CLI would wait for a line of input — eating whatever was
    // typed. So this assertion only runs when there is nobody to ask.
    if !std::io::stdin().is_terminal() {
        let rm = run_argv(&["profile", "rm", "beta"]);
        assert_eq!(rm.exit_code, 2, "stderr: {}", rm.stderr);
        assert!(rm.stderr.contains("--yes"), "stderr: {}", rm.stderr);
    }

    // --- rm --yes ---
    let rm = run_argv(&["profile", "rm", "beta", "--yes"]);
    assert_eq!(rm.exit_code, 0, "stderr: {}", rm.stderr);

    // Only "beta" is gone — the copy is still there.
    let json = read_json(&dir.path().join("profiles.json"));
    let profiles = json["profiles"].as_array().expect("an array of profiles");
    assert_eq!(profiles.len(), 1, "one profile is left: {json}");
    assert_eq!(profiles[0]["name"], "beta Copy");

    std::env::remove_var("JANUS_DATA_DIR");
}

/// The whole lifecycle, **through a running engine**.
///
/// The real engine, on the other end of a socket: `tunnel start` really
/// spawns the fake ssh, the PID registry really fills up, and the stop
/// really kills the process and empties the registry again.
///
/// The engine is the one the `support` helper starts — the same one the
/// other IPC tests use.
#[test]
fn the_whole_lifecycle_through_a_running_engine() {
    let _guard = env_guard();

    // The fake ssh — set before the engine starts, so the very first
    // tunnel it starts already uses it.
    let ssh_dir = tempfile::tempdir().unwrap();
    let (script, log) = fake_ssh(ssh_dir.path());
    std::env::set_var("JANUS_SSH_BIN", &script);

    let engine = support::Engine::start();
    let data_dir = engine.data_dir.path().to_path_buf();
    std::env::set_var("JANUS_DATA_DIR", &data_dir);

    // --- add ---
    let add = run_argv(&[
        "profile",
        "add",
        "--name",
        "demo",
        "--host",
        "localhost",
        "--forward",
        "8080:127.0.0.1:80",
    ]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);
    assert!(add.stdout.contains("demo"), "stdout: {}", add.stdout);

    // --- the file on disk: the engine wrote it ---
    let json = read_json(&data_dir.join("profiles.json"));
    assert_eq!(json["profiles"][0]["name"], "demo");
    let profile_id = json["profiles"][0]["id"]
        .as_str()
        .expect("the profile has an id")
        .to_string();

    // --- list ---
    let list = run_argv(&["profile", "list"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("demo"), "stdout: {}", list.stdout);

    // --- show ---
    let show = run_argv(&["profile", "show", "demo", "--json"]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    let shown: serde_json::Value = serde_json::from_str(show.stdout.trim()).unwrap();
    assert_eq!(shown["ssh_host_alias"], "localhost");
    assert_eq!(shown["forwards"][0]["local_port"], 8080);

    // --- start ---
    let start = run_argv(&["tunnel", "start", "demo"]);
    assert_eq!(start.exit_code, 0, "stdout: {}", start.stdout);
    assert!(
        start.stdout.contains("started demo"),
        "stdout: {}",
        start.stdout
    );

    // The fake ssh really started — and it is the only one.
    assert_eq!(
        wait_for_start_count(&log, 1, Duration::from_secs(10)),
        1,
        "the fake ssh started once"
    );

    // --- status ---
    let status = run_argv(&["tunnel", "status", "--json"]);
    assert_eq!(status.exit_code, 0, "stderr: {}", status.stderr);
    let tunnels: serde_json::Value = serde_json::from_str(status.stdout.trim()).unwrap();
    let tunnels = tunnels.as_array().expect("an array of tunnels");
    assert_eq!(tunnels.len(), 1, "one tunnel is running: {tunnels:?}");
    assert_eq!(tunnels[0]["profile_id"], profile_id);
    assert_eq!(tunnels[0]["state"], "Running");
    let pid = tunnels[0]["pid"]
        .as_i64()
        .expect("a running tunnel has a pid");

    // The registry knows about the process.
    let registry = read_registry(&data_dir.join("managed_pids.json"));
    assert_eq!(registry.len(), 1, "the registry has the pid: {registry:?}");
    assert_eq!(registry[0]["pid"].as_i64(), Some(pid));
    assert_eq!(registry[0]["profile_id"], profile_id);

    // --- stop ---
    let stop = run_argv(&["tunnel", "stop", "demo"]);
    assert_eq!(stop.exit_code, 0, "stderr: {}", stop.stderr);
    assert!(
        stop.stdout.contains("stopped demo"),
        "stdout: {}",
        stop.stdout
    );

    // The process is gone, and the registry is clean.
    assert!(!process_is_alive(pid as i32), "the ssh process is gone");
    let registry = read_registry(&data_dir.join("managed_pids.json"));
    assert!(
        registry.is_empty(),
        "the registry is cleaned up: {registry:?}"
    );

    // --- status: the tunnel is down, and it says so ---
    let status = run_argv(&["tunnel", "status", "--json"]);
    assert_eq!(status.exit_code, 0, "stderr: {}", status.stderr);
    let tunnels: serde_json::Value = serde_json::from_str(status.stdout.trim()).unwrap();
    let tunnels = tunnels.as_array().expect("an array of tunnels");
    assert_eq!(tunnels.len(), 1, "the tunnel is still known: {tunnels:?}");
    assert_eq!(tunnels[0]["state"], "Stopped");
    assert!(tunnels[0]["pid"].is_null(), "a stopped tunnel has no pid");

    // --- rm ---
    let rm = run_argv(&["profile", "rm", "demo", "--yes"]);
    assert_eq!(rm.exit_code, 0, "stderr: {}", rm.stderr);
    assert!(rm.stdout.contains("deleted demo"), "stdout: {}", rm.stdout);

    // --- the files say what happened ---
    let json = read_json(&data_dir.join("profiles.json"));
    assert!(
        json["profiles"].as_array().expect("an array of profiles").is_empty(),
        "the profile is gone: {json}"
    );
    let registry = read_registry(&data_dir.join("managed_pids.json"));
    assert!(
        registry.is_empty(),
        "no ssh process is registered: {registry:?}"
    );

    std::env::remove_var("JANUS_SSH_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}
