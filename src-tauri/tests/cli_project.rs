//! `project` 子命令的行为测试（离线路径：没有引擎在跑）。
//!
//! 所有断言放在同一个 `#[test]` 里：`JANUS_DATA_DIR` 是进程级环境变量，
//! 并行测试会互相污染。

use janus_ssh_lib::cli::{run, CliOutcome};

fn run_argv(args: &[&str]) -> CliOutcome {
    let mut argv = vec!["janus-ssh".to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    run(argv)
}

#[test]
fn the_project_commands_without_an_engine() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("JANUS_DATA_DIR", dir.path());

    // --- list：空目录 ---
    let list = run_argv(&["project", "list"]);
    assert_eq!(list.exit_code, 0, "stderr: {}", list.stderr);
    assert!(list.stdout.contains("NAME"), "stdout: {}", list.stdout);

    // --- add ---
    let add = run_argv(&["project", "add", "--name", "payments", "--color", "blue"]);
    assert_eq!(add.exit_code, 0, "stderr: {}", add.stderr);

    // --- add：名字前后的空格被 trim 掉 ---
    // 不 trim 的话，项目就叫 `" padded"`，而 `project show padded` 按名字精确
    // 匹配，永远找不到它。
    let padded = run_argv(&["project", "add", "--name", " padded ", "--color", "amber"]);
    assert_eq!(padded.exit_code, 0, "stderr: {}", padded.stderr);
    let shown = run_argv(&["project", "show", "padded"]);
    assert_eq!(shown.exit_code, 0, "stderr: {}", shown.stderr);
    assert!(
        shown.stdout.contains("name: padded\n"),
        "stdout: {}",
        shown.stdout
    );
    // 重名检查也按 trim 之后的名字算。
    let dup_padded = run_argv(&["project", "add", "--name", " padded ", "--color", "rose"]);
    assert_eq!(dup_padded.exit_code, 1, "stderr: {}", dup_padded.stderr);

    // --- 颜色不在色板里 → 用法错误（2）---
    let bad = run_argv(&["project", "add", "--name", "nope", "--color", "chartreuse"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);

    // --- 重名 → 运行时错误（1）---
    let dup = run_argv(&["project", "add", "--name", "payments", "--color", "rose"]);
    assert_eq!(dup.exit_code, 1, "stderr: {}", dup.stderr);

    // --- 一个 profile，默认未分组 ---
    let add_profile = run_argv(&[
        "profile", "add", "--name", "demo", "--host", "localhost", "--forward", "8080:80",
    ]);
    assert_eq!(add_profile.exit_code, 0, "stderr: {}", add_profile.stderr);

    // --- assign：移进项目 ---
    let assign = run_argv(&["project", "assign", "payments", "demo"]);
    assert_eq!(assign.exit_code, 0, "stderr: {}", assign.stderr);
    assert!(
        assign.stdout.contains("assigned 1 profile(s)"),
        "stdout: {}",
        assign.stdout
    );

    // --- 再 assign 一次：demo 已经在 payments 里，一个都没动 ——
    // 报的是「真的移动了几个」，不是「用户点名了几个」。
    let again = run_argv(&["project", "assign", "payments", "demo", "--json"]);
    assert_eq!(again.exit_code, 0, "stderr: {}", again.stderr);
    let parsed: serde_json::Value = serde_json::from_str(again.stdout.trim()).unwrap();
    assert_eq!(parsed["verb"], "assigned");
    assert_eq!(parsed["project"], "payments");
    assert_eq!(parsed["count"], 0, "stdout: {}", again.stdout);

    // --- profile list --project 只列该项目的 ---
    let filtered = run_argv(&["profile", "list", "--project", "payments"]);
    assert_eq!(filtered.exit_code, 0, "stderr: {}", filtered.stderr);
    assert!(filtered.stdout.contains("demo"), "stdout: {}", filtered.stdout);
    let other = run_argv(&["project", "add", "--name", "data", "--color", "green"]);
    assert_eq!(other.exit_code, 0, "stderr: {}", other.stderr);
    let empty = run_argv(&["profile", "list", "--project", "data"]);
    assert_eq!(empty.exit_code, 0, "stderr: {}", empty.stderr);
    assert!(!empty.stdout.contains("demo"), "stdout: {}", empty.stdout);

    // --- unassign ---
    let unassign = run_argv(&["project", "unassign", "demo"]);
    assert_eq!(unassign.exit_code, 0, "stderr: {}", unassign.stderr);
    let filtered = run_argv(&["profile", "list", "--project", "payments"]);
    assert!(!filtered.stdout.contains("demo"), "stdout: {}", filtered.stdout);

    // --- 再 unassign 一次：demo 已经不在任何项目里，一个都没动 ---
    let again = run_argv(&["project", "unassign", "demo", "--json"]);
    assert_eq!(again.exit_code, 0, "stderr: {}", again.stderr);
    let parsed: serde_json::Value = serde_json::from_str(again.stdout.trim()).unwrap();
    assert_eq!(parsed["count"], 0, "stdout: {}", again.stdout);

    // --- profile add --project：新建时直接放进项目 ---
    let grouped = run_argv(&[
        "profile",
        "add",
        "--name",
        "grouped",
        "--host",
        "localhost",
        "--project",
        "payments",
    ]);
    assert_eq!(grouped.exit_code, 0, "stderr: {}", grouped.stderr);
    let filtered = run_argv(&["profile", "list", "--project", "payments"]);
    assert!(
        filtered.stdout.contains("grouped"),
        "stdout: {}",
        filtered.stdout
    );

    // --- profile edit --set project=：换项目 ---
    let moved = run_argv(&["profile", "edit", "grouped", "--set", "project=data"]);
    assert_eq!(moved.exit_code, 0, "stderr: {}", moved.stderr);
    let filtered = run_argv(&["profile", "list", "--project", "data"]);
    assert!(
        filtered.stdout.contains("grouped"),
        "stdout: {}",
        filtered.stdout
    );

    // --- profile edit --set project=（空串）：退出项目 ---
    let ungrouped = run_argv(&["profile", "edit", "grouped", "--set", "project="]);
    assert_eq!(ungrouped.exit_code, 0, "stderr: {}", ungrouped.stderr);
    let filtered = run_argv(&["profile", "list", "--project", "data"]);
    assert!(
        !filtered.stdout.contains("grouped"),
        "stdout: {}",
        filtered.stdout
    );

    // --- 不存在的项目 → 运行时错误（1）---
    let missing = run_argv(&["profile", "list", "--project", "nope"]);
    assert_eq!(missing.exit_code, 1, "stderr: {}", missing.stderr);

    // --- project rm 没有 --yes → 用法错误（2）---
    let bad = run_argv(&["project", "rm", "payments"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);

    // --- show / edit / --json ---
    let show = run_argv(&["project", "show", "payments"]);
    assert_eq!(show.exit_code, 0, "stderr: {}", show.stderr);
    assert!(
        show.stdout.contains("name: payments"),
        "stdout: {}",
        show.stdout
    );
    let edited = run_argv(&["project", "edit", "payments", "--set", "color=rose"]);
    assert_eq!(edited.exit_code, 0, "stderr: {}", edited.stderr);
    let listed = run_argv(&["project", "list", "--json"]);
    assert_eq!(listed.exit_code, 0, "stderr: {}", listed.stderr);
    let parsed: serde_json::Value = serde_json::from_str(listed.stdout.trim()).unwrap();
    assert!(
        parsed
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "payments"),
        "stdout: {}",
        listed.stdout
    );

    // --- rm（--yes）→ profile 留着 ---
    let rm = run_argv(&["project", "rm", "payments", "--yes"]);
    assert_eq!(rm.exit_code, 0, "stderr: {}", rm.stderr);
    let profiles = run_argv(&["profile", "list"]);
    assert!(profiles.stdout.contains("demo"), "profile 必须留着: {}", profiles.stdout);

    // --- 未知的 --set key → 用法错误（2）---
    let bad = run_argv(&["project", "edit", "data", "--set", "nope=1"]);
    assert_eq!(bad.exit_code, 2, "stderr: {}", bad.stderr);
}
