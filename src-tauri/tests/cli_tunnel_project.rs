#![cfg(unix)]
//! `tunnel start --project` / `tunnel stop --project` —— CLI 的整组启停。
//!
//! 整组启停走 `tunnel` 子命令的现有引擎路径（spec §2.4），不在 `project` 下重复
//! 一套：名字先在本进程里解析（`load_projects()`，有引擎问引擎，没有就读文件），
//! 然后调引擎自己的 `start_project` / `stop_project`。
//!
//! `JANUS_DATA_DIR` 是进程级环境变量，所以每个测试先拿锁。

mod support;

use janus_ssh_lib::cli::{run, CliOutcome};
use std::path::Path;
use support::{env_guard, Engine};

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}

/// The daemon's registration file — its presence means an engine is there.
fn endpoint_path(dir: &Path) -> std::path::PathBuf {
    dir.join("run").join("engine.json")
}

#[track_caller]
fn assert_no_engine(dir: &Path) {
    assert!(
        !endpoint_path(dir).exists(),
        "the command must not have started a daemon"
    );
}

/// A fake ssh that stays up.
fn fake_ssh(dir: &Path) -> std::path::PathBuf {
    let script = dir.join("fake-ssh");
    std::fs::write(&script, "#!/bin/sh\nexec sleep 300\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

/// The report a `--json` answer carries.
fn report_of(outcome: &CliOutcome) -> serde_json::Value {
    serde_json::from_str(outcome.stdout.trim()).unwrap_or_else(|e| {
        panic!("stdout is not JSON ({e}): {}", outcome.stdout);
    })
}

/// An unknown project is a runtime error — and it must not start a daemon.
#[test]
fn an_unknown_project_is_an_error_and_starts_no_daemon() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let start = run_argv(&["tunnel", "start", "--project", "nope"]);
    assert_eq!(start.exit_code, 1, "stderr: {}", start.stderr);
    assert_eq!(start.kind.as_deref(), Some("ProjectNotFound"));
    assert_no_engine(dir.path());

    let stop = run_argv(&["tunnel", "stop", "--project", "nope"]);
    assert_eq!(stop.exit_code, 1, "stderr: {}", stop.stderr);
    assert_eq!(stop.kind.as_deref(), Some("ProjectNotFound"));
    assert_no_engine(dir.path());

    // An id that is well-formed but names nothing is the same answer.
    let ghost = run_argv(&[
        "tunnel",
        "start",
        "--project",
        "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
    ]);
    assert_eq!(ghost.exit_code, 1, "stderr: {}", ghost.stderr);
    assert_eq!(ghost.kind.as_deref(), Some("ProjectNotFound"));
    assert_no_engine(dir.path());

    std::env::remove_var("JANUS_DATA_DIR");
}

/// Stopping a project without an engine is an idempotent success — and it
/// starts nothing.
#[test]
fn stopping_a_project_without_an_engine_is_a_success() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    let add = run_argv(&["project", "add", "--name", "payments", "--color", "blue"]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    let stop = run_argv(&["tunnel", "stop", "--project", "payments"]);
    assert_eq!(stop.exit_code, 0, "stderr: {}", stop.stderr);
    assert!(
        stop.stdout.contains("no running tunnels"),
        "stdout: {}",
        stop.stdout
    );
    assert_no_engine(dir.path());

    // The JSON shape is the same report an engine would answer with — empty.
    let json = run_argv(&["tunnel", "stop", "--project", "payments", "--json"]);
    assert_eq!(json.exit_code, 0, "stderr: {}", json.stderr);
    let report = report_of(&json);
    assert_eq!(report["changed"], serde_json::json!([]));
    assert_eq!(report["skipped"], serde_json::json!([]));
    assert_eq!(report["failed"], serde_json::json!([]));
    assert_no_engine(dir.path());

    std::env::remove_var("JANUS_DATA_DIR");
}

/// One profile **or** one project — never both, never neither.
#[test]
fn the_invocation_must_name_a_profile_or_a_project() {
    let _guard = env_guard();
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    for args in [
        vec!["tunnel", "start"],
        vec!["tunnel", "stop"],
        vec!["tunnel", "start", "demo", "--project", "payments"],
        vec!["tunnel", "stop", "demo", "--project", "payments"],
    ] {
        let outcome = run_argv(&args);
        assert_eq!(outcome.exit_code, 2, "{args:?}: {}", outcome.stderr);
    }
    assert_no_engine(dir.path());

    std::env::remove_var("JANUS_DATA_DIR");
}

/// The group start/stop goes through the engine's `start_project` /
/// `stop_project`, and only touches the profiles of *that* project.
#[test]
fn the_group_start_and_stop_go_through_the_engine() {
    let _guard = env_guard();
    let engine = Engine::start();
    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    let ssh_dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_SSH_BIN", fake_ssh(ssh_dir.path()));

    let project = run_argv(&["project", "add", "--name", "payments", "--color", "blue"]);
    assert_eq!(project.exit_code, 0, "stderr: {}", project.stderr);
    let empty = run_argv(&["project", "add", "--name", "empty", "--color", "green"]);
    assert_eq!(empty.exit_code, 0, "stderr: {}", empty.stderr);

    let mine = run_argv(&[
        "profile",
        "add",
        "--name",
        "mine",
        "--host",
        "localhost",
        "--project",
        "payments",
    ]);
    assert_eq!(mine.exit_code, 0, "stderr: {}", mine.stderr);
    let theirs = run_argv(&["profile", "add", "--name", "theirs", "--host", "localhost"]);
    assert_eq!(theirs.exit_code, 0, "stderr: {}", theirs.stderr);

    // --- start：组内的那条起来了，组外的没动 ---
    let start = run_argv(&["tunnel", "start", "--project", "payments", "--json"]);
    assert_eq!(start.exit_code, 0, "stderr: {}", start.stderr);
    let report = report_of(&start);
    assert_eq!(report["changed"], serde_json::json!(["mine"]));
    assert_eq!(report["skipped"], serde_json::json!([]));
    assert_eq!(report["failed"], serde_json::json!([]));

    let status = run_argv(&["tunnel", "status", "--json"]);
    assert_eq!(status.exit_code, 0, "stderr: {}", status.stderr);
    assert!(
        status.stdout.contains("\"state\":\"Running\""),
        "stdout: {}",
        status.stdout
    );
    // 一个隧道 —— 组外的 profile 没有被拉起。
    let tunnels: Vec<serde_json::Value> = serde_json::from_str(status.stdout.trim()).unwrap();
    assert_eq!(tunnels.len(), 1, "stdout: {}", status.stdout);

    // --- 一个没有 profile 的项目不是错误：只是一个空的结果 ---
    let nothing = run_argv(&["tunnel", "start", "--project", "empty", "--json"]);
    assert_eq!(nothing.exit_code, 0, "stderr: {}", nothing.stderr);
    let report = report_of(&nothing);
    assert_eq!(report["changed"], serde_json::json!([]));
    assert_eq!(report["skipped"], serde_json::json!([]));
    assert_eq!(report["failed"], serde_json::json!([]));

    // --- stop：文字摘要带计数 ---
    let stop = run_argv(&["tunnel", "stop", "--project", "payments"]);
    assert_eq!(stop.exit_code, 0, "stderr: {}", stop.stderr);
    assert!(
        stop.stdout.contains("stopped 1 profile(s) in payments"),
        "stdout: {}",
        stop.stdout
    );
    assert!(
        stop.stdout.contains("skipped 0, failed 0"),
        "stdout: {}",
        stop.stdout
    );

    // 再停一次：隧道已经是 Stopped —— 整组停的是「还活着的」，所以它被跳过。
    let again = run_argv(&["tunnel", "stop", "--project", "payments", "--json"]);
    assert_eq!(again.exit_code, 0, "stderr: {}", again.stderr);
    let report = report_of(&again);
    assert_eq!(report["changed"], serde_json::json!([]));
    assert_eq!(report["skipped"], serde_json::json!(["mine"]));

    std::env::remove_var("JANUS_SSH_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// A group start reports **every** failure with its reason.
///
/// A profile whose ssh process cannot be started is a `failed` entry — the
/// summary has to name it and say why, or the user is left with a count and
/// nothing to act on.
#[test]
fn a_group_start_reports_every_failure_with_its_reason() {
    let _guard = env_guard();
    let engine = Engine::start();
    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // 一个不存在的 ssh 可执行文件 —— 进程根本起不来。
    std::env::set_var("JANUS_SSH_BIN", "/nonexistent/janus-fake-ssh");

    let project = run_argv(&["project", "add", "--name", "payments", "--color", "blue"]);
    assert_eq!(project.exit_code, 0, "stderr: {}", project.stderr);
    let doomed = run_argv(&[
        "profile",
        "add",
        "--name",
        "doomed",
        "--host",
        "localhost",
        "--project",
        "payments",
    ]);
    assert_eq!(doomed.exit_code, 0, "stderr: {}", doomed.stderr);

    let start = run_argv(&["tunnel", "start", "--project", "payments", "--json"]);
    // 报告本身还是那样 —— 引擎把失败记在 `failed` 里 —— 但退出码说
    // 「有一部分没成」。
    assert_eq!(start.exit_code, 1, "stderr: {}", start.stderr);
    let report = report_of(&start);
    assert_eq!(report["changed"], serde_json::json!([]));
    assert_eq!(report["failed"][0]["name"], "doomed");
    assert!(
        !report["failed"][0]["error"].as_str().unwrap().is_empty(),
        "the reason is carried: {}",
        start.stdout
    );

    // 文字摘要把失败和原因都打出来。
    let text = run_argv(&["tunnel", "start", "--project", "payments"]);
    assert_eq!(text.exit_code, 1, "stderr: {}", text.stderr);
    assert!(
        text.stdout.contains("failed 1"),
        "stdout: {}",
        text.stdout
    );
    assert!(
        text.stdout.contains("doomed: "),
        "the failure is named with its reason: {}",
        text.stdout
    );

    std::env::remove_var("JANUS_SSH_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}

/// A group start that **partly** failed is not a success either.
///
/// The single-profile `tunnel start` exits 1 when its tunnel fails, so the
/// group form must not be more forgiving: a script that reads the exit code
/// has to be able to tell "everything came up" from "half of it came up".
#[test]
fn a_group_start_that_partly_failed_is_not_a_success() {
    let _guard = env_guard();
    let engine = Engine::start();
    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // 一个不存在的 ssh 可执行文件 —— 进程根本起不来。
    std::env::set_var("JANUS_SSH_BIN", "/nonexistent/janus-fake-ssh");

    let project = run_argv(&["project", "add", "--name", "payments", "--color", "blue"]);
    assert_eq!(project.exit_code, 0, "stderr: {}", project.stderr);
    let doomed = run_argv(&[
        "profile",
        "add",
        "--name",
        "doomed",
        "--host",
        "localhost",
        "--project",
        "payments",
    ]);
    assert_eq!(doomed.exit_code, 0, "stderr: {}", doomed.stderr);
    // 一个被停用的 profile —— 整组启动会跳过它。
    let off = run_argv(&[
        "profile",
        "add",
        "--name",
        "off",
        "--host",
        "localhost",
        "--project",
        "payments",
    ]);
    assert_eq!(off.exit_code, 0, "stderr: {}", off.stderr);
    let disable = run_argv(&[
        "profile",
        "edit",
        "off",
        "--set",
        "behavior.enabled=false",
    ]);
    assert_eq!(disable.exit_code, 0, "stderr: {}", disable.stderr);

    let start = run_argv(&["tunnel", "start", "--project", "payments", "--json"]);
    // 报告里有跳过，也有失败 —— 退出码说「没有全成」。
    assert_eq!(start.exit_code, 1, "stderr: {}", start.stderr);
    let report = report_of(&start);
    assert_eq!(report["changed"], serde_json::json!([]));
    assert_eq!(report["skipped"], serde_json::json!(["off"]));
    assert_eq!(report["failed"][0]["name"], "doomed");

    std::env::remove_var("JANUS_SSH_BIN");
    std::env::remove_var("JANUS_DATA_DIR");
    engine.stop();
}
