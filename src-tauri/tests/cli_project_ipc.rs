#![cfg(unix)]
//! `project` 子命令走 IPC 的路径。
//!
//! 引擎在跑的时候，CLI 不碰 `projects.json` —— 它问引擎，引擎写文件。
//! 这条路径必须有测试：离线路径和 IPC 路径一旦漂移，只有这里能发现。
//!
//! 整个文件是 `#[cfg(unix)]`：`ipc::client` / `ipc::server` 只在 Unix 上存在
//! （Windows 的 TCP 传输还没实现）。

mod support;

use janus_ssh_lib::cli::{run, CliOutcome};
use support::{env_guard, Engine};

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}

#[test]
fn the_project_commands_ask_the_engine_when_one_is_running() {
    let _guard = env_guard();
    let engine = Engine::start();

    std::env::set_var("JANUS_DATA_DIR", engine.data_dir.path());

    // --- add：走 IPC ---
    let add = run_argv(&["project", "add", "--name", "payments", "--color", "blue"]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    // --- 引擎把项目写进了文件 ---
    let raw = std::fs::read_to_string(engine.data_dir.path().join("projects.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(written["projects"][0]["name"], "payments");
    let project_id = written["projects"][0]["id"].clone();

    // --- list 走 IPC：引擎的内存态里有这个项目 ---
    // 引擎的 `list_projects` 读的是它自己的缓存 —— CLI 如果是直接写文件，
    // 这里就会是空的。所以这条断言正是「add 走了 IPC」的证据。
    let list = run_argv(&["project", "list"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("payments"), "stdout: {}", list.stdout);

    // --- profile add --project：CLI 解析项目，引擎再校验它存在 ---
    let add_profile = run_argv(&[
        "profile",
        "add",
        "--name",
        "demo",
        "--host",
        "localhost",
        "--project",
        "payments",
    ]);
    assert_eq!(add_profile.exit_code, 0, "stderr: {}", add_profile.stderr);

    // --- 引擎写下的 profile 带着 project_id ---
    let raw = std::fs::read_to_string(engine.data_dir.path().join("profiles.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(written["profiles"][0]["project_id"], project_id);

    // --- profile list --project 只列该项目的 ---
    let filtered = run_argv(&["profile", "list", "--project", "payments"]);
    assert_eq!(filtered.exit_code, 0, "stderr: {}", filtered.stderr);
    assert!(filtered.stdout.contains("demo"), "stdout: {}", filtered.stdout);

    // --- assign / unassign 走 IPC ---
    let assign = run_argv(&["project", "assign", "payments", "demo"]);
    assert_eq!(assign.exit_code, 0, "stderr: {}", assign.stderr);
    let unassign = run_argv(&["project", "unassign", "demo"]);
    assert_eq!(unassign.exit_code, 0, "stderr: {}", unassign.stderr);

    // --- 不存在的项目 → 运行时错误（1）---
    let missing = run_argv(&["profile", "add", "--name", "x", "--host", "h", "--project", "nope"]);
    assert_eq!(missing.exit_code, 1, "stderr: {}", missing.stderr);

    // --- rm --yes：项目没了，profile 留着 ---
    let rm = run_argv(&["project", "rm", "payments", "--yes"]);
    assert_eq!(rm.exit_code, 0, "stderr: {}", rm.stderr);
    let raw = std::fs::read_to_string(engine.data_dir.path().join("profiles.json")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        written["profiles"][0]["name"], "demo",
        "profile 必须留着: {raw}"
    );
    assert!(
        written["profiles"][0]["project_id"].is_null(),
        "profile 回到未分组: {raw}"
    );

    engine.stop();
}
